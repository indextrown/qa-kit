//! 앱 Swift 소스를 읽어 AutoID가 런타임에 붙일 ID를 미리 계산해요 (`Tools/gen-ids/gen_ids.py`, R5).
//!
//! AutoID 규칙(`AutoID/AutoID.swift`)과 같아야 해요.
//! - VC의 뷰 프로퍼티: `<VC>.<prop>`
//! - VC가 소유한 앱 커스텀 뷰의 자식: `<ViewType>.<prop>`
//! - 커스텀 뷰 안 커스텀 뷰의 자식: `<상위 ID>.<prop>`
//! - 셀 자체: `<CellType>`
//! - 소유자 없는 커스텀 뷰(셀 등)의 자식: `<ViewType>.<prop>`
//! - 앱 부모 클래스의 프로퍼티도 포함
//!
//! 정적 분석이라 지역 변수로 만든 뷰, 타입을 추론할 수 없는 프로퍼티는 빠져요. 그때는 런타임 덤프가 정답이고
//! [`verify`]로 차이를 봐요.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use crate::base;
use crate::py;

const EXCLUDE_DIRS: [&str; 10] = [
    "Pods",
    "Carthage",
    ".build",
    "build",
    "DerivedData",
    "SourcePackages",
    ".git",
    "node_modules",
    "fastlane",
    "vendor",
];
const EXCLUDE_SUFFIX: [&str; 2] = ["Tests", "UITests"];

const UIKIT_VIEWS: [&str; 37] = [
    "UIView",
    "UIButton",
    "UILabel",
    "UIImageView",
    "UITextField",
    "UITextView",
    "UIStackView",
    "UIScrollView",
    "UITableView",
    "UICollectionView",
    "UISwitch",
    "UISlider",
    "UISegmentedControl",
    "UIActivityIndicatorView",
    "UIPageControl",
    "UIProgressView",
    "UIDatePicker",
    "UIPickerView",
    "UIVisualEffectView",
    "UISearchBar",
    "UINavigationBar",
    "UIToolbar",
    "UITabBar",
    "UIControl",
    "UIStepper",
    "UIRefreshControl",
    "UITableViewCell",
    "UICollectionViewCell",
    "UICollectionViewListCell",
    "UICollectionReusableView",
    "UITableViewHeaderFooterView",
    "MKMapView",
    "WKWebView",
    "UIWindow",
    "UIInputView",
    "UIColorWell",
    "UIEventAttributionView",
];
const UIKIT_VCS: [&str; 9] = [
    "UIViewController",
    "UITableViewController",
    "UICollectionViewController",
    "UINavigationController",
    "UITabBarController",
    "UIPageViewController",
    "UISplitViewController",
    "UIAlertController",
    "UIHostingController",
];
const CELL_BASES: [&str; 3] = [
    "UITableViewCell",
    "UICollectionViewCell",
    "UICollectionViewListCell",
];
const SWIFT_KEYWORDS: [&str; 52] = [
    "default",
    "class",
    "struct",
    "enum",
    "protocol",
    "extension",
    "func",
    "var",
    "let",
    "import",
    "return",
    "if",
    "else",
    "for",
    "while",
    "switch",
    "case",
    "in",
    "is",
    "as",
    "self",
    "Self",
    "super",
    "init",
    "deinit",
    "subscript",
    "static",
    "public",
    "private",
    "internal",
    "operator",
    "where",
    "repeat",
    "do",
    "catch",
    "throw",
    "throws",
    "try",
    "true",
    "false",
    "nil",
    "Type",
    "Protocol",
    "break",
    "continue",
    "fallthrough",
    "guard",
    "defer",
    "inout",
    "associatedtype",
    "typealias",
    "rethrows",
];
const SWIFT_KEYWORDS_MORE: [&str; 2] = ["any", "some"];

fn is_keyword(name: &str) -> bool {
    SWIFT_KEYWORDS.contains(&name) || SWIFT_KEYWORDS_MORE.contains(&name)
}

macro_rules! regex {
    ($pat:expr) => {{
        static R: OnceLock<Regex> = OnceLock::new();
        R.get_or_init(|| py::re_static($pat, ""))
    }};
}

fn view_suffix() -> &'static Regex {
    regex!(r"(View|Button|Label|Field|Control|Bar|Cell|Switch|Slider|Indicator)$")
}

// ─────────────────────────── 소스 정리 ───────────────────────────

/// 주석과 문자열 내용을 지워요(줄 수는 유지). 중괄호 짝 맞추기를 위해서예요.
pub fn strip_comments_and_strings(src: &str) -> String {
    let s: Vec<char> = src.chars().collect();
    let n = s.len();
    let starts =
        |i: usize, pat: &str| -> bool { (i..).zip(pat.chars()).all(|(j, c)| j < n && s[j] == c) };
    let find = |from: usize, pat: &str| -> Option<usize> { (from..n).find(|&j| starts(j, pat)) };
    let mut out = String::new();
    let mut i = 0;
    while i < n {
        let c = s[i];
        if starts(i, "//") {
            i = find(i, "\n").unwrap_or(n);
        } else if starts(i, "/*") {
            let mut depth = 1;
            i += 2;
            while i < n && depth > 0 {
                if starts(i, "/*") {
                    depth += 1;
                    i += 2;
                } else if starts(i, "*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    if s[i] == '\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
        } else if starts(i, "\"\"\"") {
            let j = find(i + 3, "\"\"\"").map(|j| j + 3).unwrap_or(n);
            out.push_str("\"\"");
            let newlines = s[i..j.min(n)].iter().filter(|c| **c == '\n').count();
            out.push_str(&"\n".repeat(newlines));
            i = j;
        } else if c == '"' {
            i += 1;
            let mut depth = 0; // 문자열 보간 \( ... ) 안의 괄호
            while i < n {
                if s[i] == '\\' && i + 1 < n && s[i + 1] == '(' {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if depth > 0 && s[i] == ')' {
                    depth -= 1;
                } else if s[i] == '\\' {
                    i += 1;
                } else if (s[i] == '"' && depth == 0) || s[i] == '\n' {
                    break;
                }
                i += 1;
            }
            out.push_str("\"\"");
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

// ─────────────────────────── 클래스 · 프로퍼티 추출 ───────────────────────────

fn class_re() -> &'static Regex {
    regex!(concat!(
        r"\b(?:final\s+|open\s+|public\s+|internal\s+|fileprivate\s+|private\s+|@\w+(?:\([^)]*\))?\s+)*",
        r"class\s+([A-Z]\w*)\s*(?:<[^>{]*>)?\s*(?::\s*([^{]+?))?\s*(?:where\s+[^{]+)?\{"
    ))
}

fn prop_re() -> &'static Regex {
    regex!(concat!(
        r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*",
        r"(?:(?:private|fileprivate|internal|public|open)(?:\(set\))?\s+)*",
        r"(?:(?:weak|unowned|final|lazy|dynamic|override|nonisolated)\s+)*",
        r"(let|var)\s+(\w+)\s*(?::\s*([^=\n{]+?))?\s*(=\s*(.*))?$"
    ))
}

fn init_type_re() -> &'static Regex {
    regex!(r"^([A-Z][\w.]*)\s*(?:<[^>]*>)?\s*[({]")
}

/// 선언 타입 → 비교에 쓸 이름 (`clean_type`). 배열 · 튜플 · 함수 타입은 `None`이에요.
pub fn clean_type(t: Option<&str>) -> Option<String> {
    let t = t?;
    if t.is_empty() {
        return None;
    }
    let t = py::strip(py::strip(t).trim_end_matches(['!', '?']));
    let t = regex!(r"<.*>").replace_all(t, "").into_owned();
    if t.starts_with('[') || t.starts_with('(') || t.contains("->") {
        return None;
    }
    if t.is_empty() {
        return None;
    }
    Some(t.rsplit('.').next().unwrap().to_string())
}

/// 앱의 struct · enum · protocol · typealias · actor 이름 (`parse_other_types`).
pub fn parse_other_types(text: &str) -> BTreeSet<String> {
    let clean = strip_comments_and_strings(text);
    regex!(r"\b(?:struct|enum|protocol|typealias|actor)\s+([A-Z]\w*)")
        .captures_iter(&clean)
        .map(|c| c[1].to_string())
        .collect()
}

/// 클래스 하나: 부모와 저장 프로퍼티 `(이름, 타입)`.
#[derive(Clone, Debug, Default)]
pub struct ClassInfo {
    pub superclass: Option<String>,
    pub props: Vec<(String, String)>,
}

/// 소스 하나의 클래스들 (`parse_classes`). 같은 이름이 또 나오면 프로퍼티를 이어 붙여요.
pub fn parse_classes(text: &str) -> Vec<(String, ClassInfo)> {
    let clean = strip_comments_and_strings(text);
    let mut classes: Vec<(String, ClassInfo)> = Vec::new();
    for m in class_re().captures_iter(&clean) {
        let name = m[1].to_string();
        let inherits = m.get(2).map(|g| g.as_str()).unwrap_or("");
        let first = if inherits.is_empty() {
            None
        } else {
            Some(py::strip(inherits.split(',').next().unwrap()).to_string())
        };
        let superclass = first
            .as_deref()
            .filter(|f| f.chars().next().is_some_and(char::is_uppercase))
            .and_then(|f| clean_type(Some(f)));
        let body_start = m.get(0).unwrap().end();
        let props = extract_props(&clean, body_start);
        match classes.iter_mut().find(|(n, _)| *n == name) {
            Some((_, entry)) => entry.props.extend(props),
            None => classes.push((name, ClassInfo { superclass, props })),
        }
    }
    classes
}

/// 클래스 본문 최상위(깊이 1)의 저장 프로퍼티. 줄 단위로 읽고 줄 시작 때의 깊이로 판단해요.
fn extract_props(clean: &str, start: usize) -> Vec<(String, String)> {
    let mut props = Vec::new();
    let mut depth: i64 = 1;
    let lines: Vec<&str> = clean[start..].split('\n').collect();
    for (idx, line) in lines.iter().enumerate() {
        if depth <= 0 {
            break;
        }
        if depth == 1 {
            if let Some((name, typ, has_init, ends_with_brace)) = parse_prop_line(line) {
                let mut stored = true;
                if ends_with_brace && !has_init {
                    // var x: T { ... } → didSet/willSet이면 저장, 아니면 계산 프로퍼티
                    let next = lines[idx + 1..]
                        .iter()
                        .map(|l| py::strip(l))
                        .find(|l| !l.is_empty())
                        .unwrap_or("");
                    stored = next.starts_with("didSet") || next.starts_with("willSet");
                }
                if stored {
                    props.push((name, typ));
                }
            }
        }
        depth += line.matches('{').count() as i64 - line.matches('}').count() as i64;
    }
    props
}

fn parse_prop_line(line: &str) -> Option<(String, String, bool, bool)> {
    if regex!(r"\b(static|class)\s+(let|var)\b").is_match(line) {
        return None;
    }
    if !regex!(r"\b(let|var)\s+\w+").is_match(line) {
        return None;
    }
    let stripped = py::rstrip(line);
    let ends_with_brace = stripped.ends_with('{');
    let body = if ends_with_brace {
        &stripped[..stripped.len() - 1]
    } else {
        stripped
    };
    let m = py::re_match(prop_re(), body)?;
    let name = m[2].to_string();
    let annotated = m.get(3).map(|g| g.as_str());
    let init_part = m.get(4);
    let init_expr = m.get(5).map(|g| g.as_str());
    let mut typ = clean_type(annotated);
    if typ.is_none() {
        if let Some(expr) = init_expr.filter(|e| !e.is_empty()) {
            if let Some(im) = py::re_match(init_type_re(), py::strip(expr)) {
                typ = clean_type(Some(&im[1]));
            }
        }
    }
    let typ = typ?;
    if ends_with_brace && init_expr.is_some() {
        // let x = Foo().then {  ← 초기화 클로저, 저장 프로퍼티
        return Some((name, typ, true, true));
    }
    Some((name, typ, init_part.is_some(), ends_with_brace))
}

// ─────────────────────────── 타입 판별 ───────────────────────────

/// 앱 클래스 모음과 판별 규칙 (`Model`).
pub struct Model {
    pub classes: BTreeMap<String, ClassInfo>,
    other_types: BTreeSet<String>,
    view_props_cache: std::cell::RefCell<HashMap<String, Vec<(String, String)>>>,
}

impl Model {
    pub fn new(classes: BTreeMap<String, ClassInfo>, other_types: BTreeSet<String>) -> Model {
        let other_types = other_types
            .into_iter()
            .filter(|t| !classes.contains_key(t))
            .collect();
        Model {
            classes,
            other_types,
            view_props_cache: Default::default(),
        }
    }

    pub fn chain(&self, name: &str) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        let mut cur = Some(name.to_string());
        while let Some(n) = cur.filter(|n| !n.is_empty() && !seen.contains(n)) {
            cur = self.classes.get(&n).and_then(|c| c.superclass.clone());
            seen.push(n);
        }
        seen
    }

    pub fn is_app(&self, name: &str) -> bool {
        self.classes.contains_key(name)
    }

    pub fn is_view(&self, name: &str) -> bool {
        if name.is_empty() || self.other_types.contains(name) {
            return false; // 앱의 struct/enum/protocol
        }
        let chain = self.chain(name);
        for t in &chain {
            if UIKIT_VIEWS.contains(&t.as_str()) {
                return true;
            }
            if UIKIT_VCS.contains(&t.as_str()) {
                return false;
            }
        }
        let last = chain.last().unwrap();
        // 외부 라이브러리 타입: 이름으로 추정 (예: MapView)
        !self.is_app(last) && view_suffix().is_match(last)
    }

    pub fn is_vc(&self, name: &str) -> bool {
        self.chain(name).iter().any(|t| {
            UIKIT_VCS.contains(&t.as_str()) || (!self.is_app(t) && t.ends_with("ViewController"))
        })
    }

    pub fn is_cell(&self, name: &str) -> bool {
        // UIKit 셀 계열(UI…Cell)을 상속하면 셀이에요.
        self.chain(name).iter().any(|t| {
            CELL_BASES.contains(&t.as_str())
                || (!self.is_app(t) && t.starts_with("UI") && t.ends_with("Cell"))
        })
    }

    /// 앱 클래스와 앱 부모 클래스들의 뷰 프로퍼티 (AutoID Mirror 순회와 같아요).
    pub fn view_props(&self, name: &str) -> Vec<(String, String)> {
        if let Some(hit) = self.view_props_cache.borrow().get(name) {
            return hit.clone();
        }
        let mut result = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for t in self.chain(name) {
            if !self.is_app(&t) {
                break;
            }
            for (prop, typ) in &self.classes[&t].props {
                if seen.contains(prop) {
                    continue;
                }
                if self.is_view(typ) {
                    seen.insert(prop.clone());
                    result.push((clean_prop_name(prop), typ.clone()));
                }
            }
        }
        self.view_props_cache
            .borrow_mut()
            .insert(name.to_string(), result.clone());
        result
    }
}

fn clean_prop_name(name: &str) -> String {
    name.strip_prefix('_').unwrap_or(name).to_string()
}

// ─────────────────────────── ID 트리 ───────────────────────────

/// ID 트리 마디. `kind`는 vc · cell · view · swiftui, 잎은 `type`을 가져요.
#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub id: Option<String>,
    pub kind: Option<String>,
    pub typ: Option<String>,
    pub children: Vec<Node>,
}

/// Swift 소스들 → (ID 트리, 모델, 읽은 파일 수) (`build`). 경로가 상대면 `cwd` 기준이에요.
pub fn build(sources: &[PathBuf], exclude: &[PathBuf], cwd: &Path) -> (Vec<Node>, Model, usize) {
    let mut classes: BTreeMap<String, ClassInfo> = BTreeMap::new();
    let mut other_types = BTreeSet::new();
    let excl: Vec<PathBuf> = exclude.iter().map(|e| base::resolve(e, cwd)).collect();
    let files: Vec<PathBuf> = iter_swift_files(sources, cwd)
        .into_iter()
        .filter(|f| !excl.iter().any(|e| inside(f, e, cwd)))
        .collect();
    for f in &files {
        let Ok(text) = py::read_text_lossy(&cwd.join(f)) else {
            continue;
        };
        other_types.extend(parse_other_types(&text));
        for (name, entry) in parse_classes(&text) {
            match classes.get_mut(&name) {
                Some(existing) => {
                    existing.props.extend(entry.props);
                    if existing.superclass.is_none() {
                        existing.superclass = entry.superclass;
                    }
                }
                None => {
                    classes.insert(name, entry);
                }
            }
        }
    }
    let model = Model::new(classes, other_types);

    // 다른 앱 뷰의 프로퍼티로 쓰이는 타입 = 소유자가 있는 뷰 (최상위 이름공간 불필요)
    let mut nested_types = BTreeSet::new();
    for name in model.classes.keys() {
        if model.is_view(name) {
            for (_, typ) in model.view_props(name) {
                if model.is_app(&typ) {
                    nested_types.insert(typ);
                }
            }
        }
    }

    struct Root {
        kind: &'static str,
        name: String,
        props: Vec<(String, String)>,
    }
    let mut roots: Vec<Root> = Vec::new();
    let mut vc_owned = BTreeSet::new();
    // VC 소유 뷰 타입 → 같은 VC가 직접 가진 다른 뷰 타입들 (하위 경로에서 제외)
    let mut vc_siblings: HashMap<String, BTreeSet<String>> = HashMap::new();
    for name in model.classes.keys() {
        if model.is_vc(name) {
            let mut props = model.view_props(name);
            let chain = model.chain(name);
            if chain.iter().any(|t| t == "UICollectionViewController") {
                props.push(("collectionView".into(), "UICollectionView".into()));
            }
            if chain.iter().any(|t| t == "UITableViewController") {
                props.push(("tableView".into(), "UITableView".into()));
            }
            let direct: BTreeSet<String> = props.iter().map(|(_, t)| t.clone()).collect();
            for (_, typ) in &props {
                if model.is_app(typ) {
                    vc_owned.insert(typ.clone());
                    let entry = vc_siblings.entry(typ.clone()).or_default();
                    entry.extend(direct.iter().filter(|t| *t != typ).cloned());
                }
            }
            if !props.is_empty() {
                roots.push(Root {
                    kind: "vc",
                    name: name.clone(),
                    props,
                });
            }
        }
    }
    for name in model.classes.keys() {
        if !model.is_view(name) || !model.is_app(name) {
            continue;
        }
        if vc_owned.contains(name) || model.is_cell(name) || !nested_types.contains(name) {
            roots.push(Root {
                kind: "view",
                name: name.clone(),
                props: model.view_props(name),
            });
        }
    }

    let mut trees = Vec::new();
    for root in roots {
        let is_cell = model.is_cell(&root.name);
        let mut node = Node {
            name: root.name.clone(),
            id: (root.kind == "view" && is_cell).then(|| root.name.clone()),
            kind: Some(if root.kind == "vc" {
                "vc".into()
            } else if is_cell {
                "cell".into()
            } else {
                "view".into()
            }),
            typ: None,
            children: Vec::new(),
        };
        for (prop, typ) in &root.props {
            if root.kind == "vc" {
                node.children.push(Node {
                    name: prop.clone(),
                    id: Some(format!("{}.{prop}", root.name)),
                    kind: None,
                    typ: Some(typ.clone()),
                    children: Vec::new(),
                });
            } else {
                if vc_siblings.get(&root.name).is_some_and(|s| s.contains(typ)) {
                    continue; // 같은 VC가 직접 가진 뷰 → VC 이름공간에 있음 (AutoID와 같아요)
                }
                let path = format!("{}.{prop}", root.name);
                node.children.push(subtree(
                    &model,
                    prop,
                    typ,
                    &path,
                    std::slice::from_ref(&root.name),
                    0,
                ));
            }
        }
        trees.push(node);
    }
    (trees, model, files.len())
}

fn subtree(
    model: &Model,
    prop: &str,
    typ: &str,
    path: &str,
    stack: &[String],
    depth: usize,
) -> Node {
    let mut node = Node {
        name: prop.to_string(),
        id: Some(path.to_string()),
        kind: None,
        typ: Some(typ.to_string()),
        children: Vec::new(),
    };
    if model.is_app(typ) && !stack.iter().any(|s| s == typ) && depth < 6 {
        let mut next = stack.to_vec();
        next.push(typ.to_string());
        for (child, ctyp) in model.view_props(typ) {
            node.children.push(subtree(
                model,
                &child,
                &ctyp,
                &format!("{path}.{child}"),
                &next,
                depth + 1,
            ));
        }
    }
    node
}

fn inside(path: &Path, folder: &Path, cwd: &Path) -> bool {
    base::resolve(path, cwd).starts_with(folder)
}

/// `Path.rglob("*.swift")`와 같은 순서(폴더를 먼저 내려가는 앞순서, 같은 폴더는 디렉터리 읽기 순서)로 모아요.
/// 심볼릭 링크 폴더는 따라가지 않아요. 이름이 `.swift`로 끝나는 폴더도 파이썬처럼 모아요(읽기에서 걸러져요).
pub fn iter_swift_files(sources: &[PathBuf], cwd: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in sources {
        let abs = cwd.join(root);
        if abs.is_file() && root.extension().is_some_and(|e| e == "swift") {
            out.push(root.clone());
            continue;
        }
        let mut dirs = Vec::new();
        walk_dirs(root, cwd, &mut dirs);
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(cwd.join(&dir)) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.ends_with(".swift") {
                    continue;
                }
                let p = dir.join(&name);
                let rel_dirs: Vec<String> = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .parent()
                    .map(|d| {
                        d.components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                if rel_dirs.iter().any(|d| EXCLUDE_DIRS.contains(&d.as_str())) {
                    continue;
                }
                if rel_dirs
                    .iter()
                    .any(|d| EXCLUDE_SUFFIX.iter().any(|s| d.ends_with(s)))
                {
                    continue;
                }
                out.push(p);
            }
        }
    }
    out
}

fn walk_dirs(dir: &Path, cwd: &Path, out: &mut Vec<PathBuf>) {
    let abs = cwd.join(dir);
    if !abs.is_dir() {
        return;
    }
    out.push(dir.to_path_buf());
    let Ok(entries) = std::fs::read_dir(&abs) else {
        return;
    };
    let entries: Vec<_> = entries.flatten().collect();
    for entry in entries {
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.is_dir() {
            walk_dirs(&dir.join(entry.file_name()), cwd, out);
        }
    }
}

/// ID → 타입 (`id_types`): 잎은 선언 타입, 루트는 이름이에요.
pub fn id_types(trees: &[Node]) -> Vec<(String, String)> {
    fn walk(node: &Node, out: &mut Vec<(String, String)>) {
        if let Some(id) = &node.id {
            let typ = node.typ.clone().unwrap_or_else(|| node.name.clone());
            match out.iter_mut().find(|(k, _)| k == id) {
                Some(slot) => slot.1 = typ,
                None => out.push((id.clone(), typ)),
            }
        }
        for c in &node.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    for t in trees {
        walk(t, &mut out);
    }
    out
}

/// 트리의 모든 ID (`all_ids`).
pub fn all_ids(trees: &[Node]) -> BTreeSet<String> {
    id_types(trees).into_iter().map(|(id, _)| id).collect()
}

// ─────────────────────────── Swift 출력 ───────────────────────────

/// `QAIDs.swift` 내용 (`render_swift`).
pub fn render_swift(trees: &[Node], header_note: &str) -> String {
    let mut lines: Vec<String> = vec![
        "// 자동 생성 파일 — 직접 수정하지 마세요. `qakit gen-ids`가 다시 만듭니다.".into(),
        format!("// {header_note}"),
        "//".into(),
        "// 사용: el(QAID.LoginView.loginButton)".into(),
        "//       복합 컴포넌트는 .id  예) el(QAID.LoginView.emailField.id)".into(),
        "//       셀은 .id + index/라벨  예) app.cells.matching(identifier: QAID.ShipCell.id)"
            .into(),
        "".into(),
        "// swiftlint:disable all".into(),
        "enum QAID {".into(),
    ];
    for t in trees {
        lines.extend(render_node(t, 1, true));
    }
    lines.push("}".into());
    lines.join("\n") + "\n"
}

fn ident(name: &str) -> String {
    if name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit() || c.is_numeric())
    {
        // SwiftUI 순서 번호 ID (LoginView.Button.0) → 상수 이름은 QAID.LoginView.Button._0
        return format!("_{name}");
    }
    if is_keyword(name) {
        format!("`{name}`")
    } else {
        name.to_string()
    }
}

/// 점으로 나뉜 ID 문자열들을 트리에 합쳐요(SwiftUI ID용) (`merge_ids`). 같은 루트 이름이 있으면 그 밑에 넣어요.
pub fn merge_ids(trees: &mut Vec<Node>, ids: &[String], kind: &str) {
    let ids: BTreeSet<&String> = ids.iter().collect();
    for full in ids {
        let parts: Vec<&str> = full.split('.').collect();
        // 파이썬은 이름 → 루트 사전을 써서 같은 이름이면 마지막 루트예요.
        let root_index = match trees.iter().rposition(|t| t.name == parts[0]) {
            Some(i) => i,
            None => {
                trees.push(Node {
                    name: parts[0].to_string(),
                    id: None,
                    kind: Some(kind.to_string()),
                    typ: None,
                    children: Vec::new(),
                });
                trees.len() - 1
            }
        };
        let mut node = &mut trees[root_index];
        for (i, seg) in parts.iter().enumerate().skip(1) {
            let pos = match node.children.iter().position(|c| c.name == *seg) {
                Some(p) => p,
                None => {
                    node.children.push(Node {
                        name: seg.to_string(),
                        id: None,
                        kind: Some(kind.to_string()),
                        typ: None,
                        children: Vec::new(),
                    });
                    node.children.len() - 1
                }
            };
            let child = &mut node.children[pos];
            if i == parts.len() - 1 {
                child.id = Some(full.to_string());
            }
            node = child;
        }
    }
}

fn render_node(node: &Node, level: usize, root: bool) -> Vec<String> {
    let pad = "    ".repeat(level);
    let mut out = Vec::new();
    if node.children.is_empty() && !root {
        out.push(format!(
            "{pad}static let {} = \"{}\"",
            ident(&node.name),
            node.id.as_deref().unwrap_or("None")
        ));
        return out;
    }
    let comment = match node.kind.as_deref() {
        Some("vc") => "  // ViewController",
        Some("cell") => "  // 셀",
        Some("swiftui") => "  // SwiftUI",
        _ => "",
    };
    out.push(format!("{pad}enum {} {{{comment}", ident(&node.name)));
    if let Some(id) = &node.id {
        out.push(format!("{pad}    static let id = \"{id}\""));
    }
    let mut used: BTreeSet<&str> = BTreeSet::from(["id"]);
    for c in &node.children {
        if used.contains(c.name.as_str()) {
            continue; // 같은 이름 충돌 방지
        }
        used.insert(&c.name);
        out.extend(render_node(c, level + 1, false));
    }
    out.push(format!("{pad}}}"));
    out
}

fn declared_as_uikit(model: &Model, typ: Option<&str>) -> bool {
    typ.is_some_and(|t| !t.is_empty() && !model.is_app(t) && t.starts_with("UI"))
}

fn inherits_external(model: &Model, typ: Option<&str>) -> bool {
    let Some(t) = typ.filter(|t| !t.is_empty() && model.is_app(t)) else {
        return false;
    };
    !model.is_app(model.chain(t).last().unwrap())
}

// ─────────────────────────── 런타임 비교 ───────────────────────────

/// 덤프에 나온 ID와 만든 ID 비교 → (일치, 누락, 외부) (`verify`).
pub fn verify(
    generated: &BTreeSet<String>,
    model: &Model,
    dump_files: &[PathBuf],
    types: &[(String, String)],
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut runtime = BTreeSet::new();
    for f in dump_files {
        let text = py::read_text_lossy(f).unwrap_or_default();
        for c in regex!(r"#([A-Za-z_][\w.]*)").captures_iter(&text) {
            runtime.insert(c[1].to_string());
        }
    }
    let type_of = |id: &str| -> Option<&str> {
        let parent = match id.rsplit_once('.') {
            Some((p, _)) => p,
            None => id,
        };
        types
            .iter()
            .find(|(k, _)| k == parent)
            .map(|(_, v)| v.as_str())
    };
    let (mut matched, mut missing, mut external) = (Vec::new(), Vec::new(), Vec::new());
    for rid in runtime {
        let root = rid.split('.').next().unwrap();
        if generated.contains(&rid) {
            matched.push(rid); // SwiftUI ID는 struct라 model(class 목록)에 없으므로 먼저 봐요
        } else if crate::tools::scenario::rule_id().is_match(&rid) {
            external.push(rid); // 실행 중 위치로 정해지는 규칙 ID
        } else if !model.is_app(root) {
            external.push(rid); // 외부 SDK 클래스 또는 에셋 이름
        } else if !types.is_empty() && inherits_external(model, type_of(&rid)) {
            external.push(rid); // 외부 SDK 부모 클래스의 프로퍼티 (소스 없음)
        } else if !types.is_empty() && declared_as_uikit(model, type_of(&rid)) {
            // `var x: UIView?`로 선언하고 실제로는 앱의 하위 클래스를 넣으면 소스의 선언만으로는 알 수 없어요.
            external.push(rid);
        } else {
            missing.push(rid);
        }
    }
    (matched, missing, external)
}
