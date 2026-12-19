//! 파이썬 3.9 `argparse`를 그대로 옮긴 인자 읽기 · 도움말 · 오류 문구 (Q13, D-40).
//!
//! qakit은 파이썬 시절부터 argparse 규칙으로 인자를 받았어요. 받는 입력 · 고른 값 · 오류 문구(`usage:` 줄과
//! `qakit: error:` 줄) · 도움말이 모두 같아야 해서(R2 · R3 · Q9) 다른 파서 대신 argparse의 읽는 순서를 그대로 옮겼어요.
//! 기준은 macOS `/usr/bin/python3`(3.9.6)의 `argparse.py` · `textwrap.py`예요. 함수 이름은 파이썬 쪽 이름을 따랐어요.
//!
//! 옮기지 않은 것: `fromfile_prefix_chars` · `parse_intermixed_args` · `REMAINDER` · 별칭(aliases) · 도움말 `%` 치환
//! (qakit 명령 트리가 쓰지 않아요).

use std::collections::{HashMap, HashSet};

use fancy_regex::Regex as FancyRegex;
use serde_json::{json, Map, Value};

use qakit_core::py;

pub type Namespace = Map<String, Value>;

// ─────────────────────────────── 명령 트리 ───────────────────────────────

/// 값 하나의 형(argparse `type=`). 이름은 오류 문구(`invalid int value`)에 써요.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Str,
    Int,
    Float,
}

/// argparse `nargs`. `One`은 `nargs=None`(값 하나)이에요.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nargs {
    One,
    Optional,
    Star,
    Plus,
    Zero,
    Parser,
}

/// argparse 액션 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Help,
    Version,
    Store(Ty),
    StoreConst,
    StoreTrue,
    StoreFalse,
    Append,
    SubParsers,
}

#[derive(Clone, Debug)]
pub struct Action {
    pub act: Act,
    pub option_strings: Vec<&'static str>,
    /// `None`은 `dest=SUPPRESS`예요.
    pub dest: Option<&'static str>,
    pub nargs: Nargs,
    pub konst: Value,
    /// `None`은 `default=SUPPRESS`예요.
    pub default: Option<Value>,
    pub choices: Option<Vec<&'static str>>,
    pub required: bool,
    pub help: Option<&'static str>,
    pub metavar: Option<&'static str>,
}

impl Action {
    pub fn help(&mut self, text: &'static str) -> &mut Self {
        self.help = Some(text);
        self
    }
    pub fn metavar(&mut self, text: &'static str) -> &mut Self {
        self.metavar = Some(text);
        self
    }
    pub fn choices(&mut self, choices: &[&'static str]) -> &mut Self {
        self.choices = Some(choices.to_vec());
        self
    }
    pub fn default(&mut self, value: Value) -> &mut Self {
        self.default = Some(value);
        self
    }
    pub fn suppress(&mut self) -> &mut Self {
        self.default = None;
        self
    }
    pub fn dest(&mut self, dest: &'static str) -> &mut Self {
        self.dest = Some(dest);
        self
    }
    pub fn int(&mut self) -> &mut Self {
        self.act = Act::Store(Ty::Int);
        self
    }
    pub fn float(&mut self) -> &mut Self {
        self.act = Act::Store(Ty::Float);
        self
    }
    pub fn required(&mut self) -> &mut Self {
        self.required = true;
        self
    }
    /// `nargs="?"`와 값을 생략했을 때의 `const`.
    pub fn optional(&mut self, konst: &'static str) -> &mut Self {
        self.nargs = Nargs::Optional;
        self.konst = json!(konst);
        self
    }
    fn ty(&self) -> Ty {
        match self.act {
            Act::Store(ty) => ty,
            _ => Ty::Str,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SubParser {
    pub name: &'static str,
    pub help: Option<&'static str>,
    pub parser: Parser,
}

#[derive(Clone, Debug)]
pub struct Parser {
    pub prog: String,
    pub description: Option<&'static str>,
    pub actions: Vec<Action>,
    /// 함께 쓸 수 없는 묶음(액션 번호)과 그중 하나가 꼭 있어야 하는지.
    pub groups: Vec<(Vec<usize>, bool)>,
    /// `add_subparsers` 액션의 하위 명령(넣은 순서).
    pub subs: Vec<SubParser>,
    /// `set_defaults(func=...)`
    pub func: Option<&'static str>,
}

impl Parser {
    /// `-h, --help`가 들어 있는 빈 파서.
    pub fn new(prog: impl Into<String>, description: Option<&'static str>) -> Self {
        let mut parser = Parser {
            prog: prog.into(),
            description,
            actions: Vec::new(),
            groups: Vec::new(),
            subs: Vec::new(),
            func: None,
        };
        parser
            .push(Act::Help, &["-h", "--help"], Nargs::Zero)
            .suppress()
            .dest("help")
            .help("show this help message and exit");
        parser
    }

    fn push(&mut self, act: Act, strings: &[&'static str], nargs: Nargs) -> &mut Action {
        let dest = if strings.is_empty() {
            None
        } else {
            // argparse: 첫 `--긴` 이름, 없으면 첫 이름에서 `-`를 떼고 `-`를 `_`로.
            let first = strings
                .iter()
                .find(|s| s.starts_with("--"))
                .unwrap_or(&strings[0]);
            let name = first.trim_start_matches('-').replace('-', "_");
            Some(&*Box::leak(name.into_boxed_str()))
        };
        let default = match act {
            Act::StoreTrue => Some(json!(false)),
            Act::StoreFalse => Some(json!(true)),
            _ => Some(Value::Null),
        };
        let konst = match act {
            Act::StoreTrue => json!(true),
            Act::StoreFalse => json!(false),
            _ => Value::Null,
        };
        self.actions.push(Action {
            act,
            option_strings: strings.to_vec(),
            dest,
            nargs,
            konst,
            default,
            choices: None,
            required: false,
            help: None,
            metavar: None,
        });
        self.actions.last_mut().unwrap()
    }

    /// 값 하나를 받는 옵션(`store`).
    pub fn opt(&mut self, strings: &[&'static str]) -> &mut Action {
        self.push(Act::Store(Ty::Str), strings, Nargs::One)
    }
    pub fn flag(&mut self, strings: &[&'static str]) -> &mut Action {
        self.push(Act::StoreTrue, strings, Nargs::Zero)
    }
    pub fn flag_false(&mut self, strings: &[&'static str]) -> &mut Action {
        self.push(Act::StoreFalse, strings, Nargs::Zero)
    }
    pub fn append(&mut self, strings: &[&'static str]) -> &mut Action {
        self.push(Act::Append, strings, Nargs::One)
    }
    pub fn store_const(&mut self, strings: &[&'static str], konst: &'static str) -> &mut Action {
        let action = self.push(Act::StoreConst, strings, Nargs::Zero);
        action.konst = json!(konst);
        action
    }
    pub fn version(&mut self, strings: &[&'static str]) -> &mut Action {
        let action = self.push(Act::Version, strings, Nargs::Zero);
        action.dest = None;
        action.default = None;
        action
    }
    /// 자리 인자. `nargs`가 `?` · `*`가 아니면 꼭 있어야 해요(argparse와 같게 `*`도 required).
    pub fn pos(&mut self, dest: &'static str, nargs: Nargs) -> &mut Action {
        let action = self.push(Act::Store(Ty::Str), &[], nargs);
        action.dest = Some(dest);
        action.required = nargs != Nargs::Optional;
        action
    }
    /// 하위 명령 자리(`add_subparsers(dest=..., required=True)`).
    pub fn subparsers(&mut self, dest: &'static str, subs: Vec<SubParser>) {
        let action = self.push(Act::SubParsers, &[], Nargs::Parser);
        action.dest = Some(dest);
        action.required = true;
        self.subs = subs;
    }
    /// 함께 쓸 수 없는 묶음. 옵션은 첫 이름으로 가리켜요.
    pub fn group(&mut self, names: &[&str], required: bool) {
        let ids = names
            .iter()
            .map(|name| {
                self.actions
                    .iter()
                    .position(|a| a.option_strings.first() == Some(name))
                    .unwrap_or_else(|| panic!("묶음의 옵션이 없어요: {name}"))
            })
            .collect();
        self.groups.push((ids, required));
    }

    pub fn sub(&self, name: &str) -> Option<&Parser> {
        self.subs.iter().find(|s| s.name == name).map(|s| &s.parser)
    }

    /// 옵션 문자열 → 액션 번호 (argparse `_option_string_actions`, 넣은 순서).
    fn option_string_actions(&self) -> Vec<(&'static str, usize)> {
        let mut out = Vec::new();
        for (index, action) in self.actions.iter().enumerate() {
            for s in &action.option_strings {
                out.push((*s, index));
            }
        }
        out
    }
}

// ─────────────────────────────── 읽기 ───────────────────────────────

/// 읽기가 끝나지 않은 까닭. 출력과 종료 코드는 [`Stop::finish`]가 argparse처럼 내요.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// `-h`: 그 명령의 도움말(stdout, 종료 코드 0)
    Help(String),
    /// `--version`(stdout, 종료 코드 0)
    Version,
    /// usage 줄(stderr) + `<prog>: error: <문구>`, 종료 코드 2
    Error {
        usage: String,
        prog: String,
        message: String,
    },
}

impl Stop {
    /// argparse `error()`가 내는 stderr 전체.
    pub fn stderr(&self) -> String {
        match self {
            Stop::Error {
                usage,
                prog,
                message,
            } => format!("{usage}{prog}: error: {message}\n"),
            _ => String::new(),
        }
    }
}

/// argparse `parse_args`: 남은 인자가 있으면 맨 위 명령의 `unrecognized arguments` 오류예요.
pub fn parse_args(parser: &Parser, args: &[String], width: usize) -> Result<Namespace, Stop> {
    let ctx = Ctx { width };
    let (namespace, extras) = ctx.parse_known_args(parser, args)?;
    if !extras.is_empty() {
        return Err(ctx.error(
            parser,
            format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(namespace)
}

struct Ctx {
    width: usize,
}

/// 인자 하나를 옵션으로 읽은 결과(argparse `option_tuple`). 액션이 없으면 모르는 옵션이에요.
#[derive(Clone, Debug)]
struct OptionTuple {
    action: Option<usize>,
    option_string: String,
    explicit: Option<String>,
}

fn action_name(action: &Action) -> Option<String> {
    if !action.option_strings.is_empty() {
        Some(action.option_strings.join("/"))
    } else if let Some(metavar) = action.metavar {
        Some(metavar.to_string())
    } else {
        action.dest.map(String::from)
    }
}

fn is_negative_number(s: &str) -> bool {
    // `^-\d+$|^-\d*\.\d+$` (`\d`는 유니코드 숫자)
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^(?:-\d+|-\d*\.\d+)$").unwrap())
        .is_match(s)
}

impl Ctx {
    fn error(&self, parser: &Parser, message: String) -> Stop {
        Stop::Error {
            usage: format_usage(parser, self.width),
            prog: parser.prog.clone(),
            message,
        }
    }

    fn argument_error(&self, parser: &Parser, action: &Action, message: String) -> Stop {
        let message = match action_name(action) {
            Some(name) => format!("argument {name}: {message}"),
            None => message,
        };
        self.error(parser, message)
    }

    /// argparse `parse_known_args`: 새 Namespace에 기본값을 넣고 읽은 뒤, 남은 인자(아래 명령 것까지)를 돌려줘요.
    fn parse_known_args(
        &self,
        parser: &Parser,
        args: &[String],
    ) -> Result<(Namespace, Vec<String>), Stop> {
        let mut namespace = Namespace::new();
        for action in &parser.actions {
            if let (Some(dest), Some(default)) = (action.dest, &action.default) {
                if !namespace.contains_key(dest) {
                    namespace.insert(dest.to_string(), default.clone());
                }
            }
        }
        if let Some(func) = parser.func {
            namespace
                .entry("func".to_string())
                .or_insert_with(|| json!(func));
        }
        let mut unrecognized = Vec::new();
        let mut extras = self.parse_inner(parser, args, &mut namespace, &mut unrecognized)?;
        extras.extend(unrecognized);
        Ok((namespace, extras))
    }

    fn parse_optional(&self, parser: &Parser, arg: &str) -> Result<Option<OptionTuple>, Stop> {
        if arg.is_empty() || !arg.starts_with('-') {
            return Ok(None);
        }
        let map = parser.option_string_actions();
        let find = |s: &str| map.iter().find(|(name, _)| *name == s).map(|(_, i)| *i);
        if let Some(index) = find(arg) {
            return Ok(Some(OptionTuple {
                action: Some(index),
                option_string: arg.to_string(),
                explicit: None,
            }));
        }
        if arg.chars().count() == 1 {
            return Ok(None);
        }
        if let Some((option_string, explicit)) = arg.split_once('=') {
            if let Some(index) = find(option_string) {
                return Ok(Some(OptionTuple {
                    action: Some(index),
                    option_string: option_string.to_string(),
                    explicit: Some(explicit.to_string()),
                }));
            }
        }
        let tuples = self.get_option_tuples(parser, arg);
        if tuples.len() > 1 {
            let options: Vec<&str> = tuples.iter().map(|t| t.option_string.as_str()).collect();
            return Err(self.error(
                parser,
                format!("ambiguous option: {arg} could match {}", options.join(", ")),
            ));
        }
        if let Some(tuple) = tuples.into_iter().next() {
            return Ok(Some(tuple));
        }
        // 음수처럼 생긴 옵션이 없어서 음수는 자리 인자예요.
        if is_negative_number(arg) {
            return Ok(None);
        }
        if arg.contains(' ') {
            return Ok(None);
        }
        Ok(Some(OptionTuple {
            action: None,
            option_string: arg.to_string(),
            explicit: None,
        }))
    }

    fn get_option_tuples(&self, parser: &Parser, arg: &str) -> Vec<OptionTuple> {
        let map = parser.option_string_actions();
        let mut result = Vec::new();
        let second = arg.chars().nth(1);
        if second == Some('-') {
            let (prefix, explicit) = match arg.split_once('=') {
                Some((p, e)) => (p, Some(e.to_string())),
                None => (arg, None),
            };
            for (name, index) in &map {
                if name.starts_with(prefix) {
                    result.push(OptionTuple {
                        action: Some(*index),
                        option_string: name.to_string(),
                        explicit: explicit.clone(),
                    });
                }
            }
        } else {
            let short_prefix: String = arg.chars().take(2).collect();
            let short_explicit: String = arg.chars().skip(2).collect();
            for (name, index) in &map {
                if *name == short_prefix {
                    result.push(OptionTuple {
                        action: Some(*index),
                        option_string: name.to_string(),
                        explicit: Some(short_explicit.clone()),
                    });
                } else if name.starts_with(arg) {
                    result.push(OptionTuple {
                        action: Some(*index),
                        option_string: name.to_string(),
                        explicit: None,
                    });
                }
            }
        }
        result
    }

    #[allow(clippy::too_many_lines)]
    fn parse_inner(
        &self,
        parser: &Parser,
        args: &[String],
        namespace: &mut Namespace,
        unrecognized: &mut Vec<String>,
    ) -> Result<Vec<String>, Stop> {
        // 함께 쓸 수 없는 액션끼리
        let mut conflicts: HashMap<usize, Vec<usize>> = HashMap::new();
        for (ids, _) in &parser.groups {
            for (i, id) in ids.iter().enumerate() {
                let entry = conflicts.entry(*id).or_default();
                entry.extend(&ids[..i]);
                entry.extend(&ids[i + 1..]);
            }
        }

        // 옵션 자리와 패턴(O: 옵션, A: 값, -: `--`)
        let mut option_indices: HashMap<usize, OptionTuple> = HashMap::new();
        let mut pattern = String::new();
        let mut iter = args.iter().enumerate();
        while let Some((i, arg)) = iter.next() {
            if arg == "--" {
                pattern.push('-');
                for _ in iter.by_ref() {
                    pattern.push('A');
                }
                break;
            }
            match self.parse_optional(parser, arg)? {
                None => pattern.push('A'),
                Some(tuple) => {
                    option_indices.insert(i, tuple);
                    pattern.push('O');
                }
            }
        }

        let mut state = State {
            seen: HashSet::new(),
            seen_non_default: HashSet::new(),
        };
        let mut extras: Vec<String> = Vec::new();
        let mut positionals: Vec<usize> = parser
            .actions
            .iter()
            .enumerate()
            .filter(|(_, a)| a.option_strings.is_empty())
            .map(|(i, _)| i)
            .collect();

        let max_option_index = option_indices.keys().max().copied();
        let mut start = 0usize;
        if let Some(max) = max_option_index {
            while start <= max {
                let next_option = *option_indices
                    .keys()
                    .filter(|i| **i >= start)
                    .min()
                    .unwrap();
                if start != next_option {
                    let end = self.consume_positionals(
                        parser,
                        args,
                        &pattern,
                        start,
                        &mut positionals,
                        &conflicts,
                        &mut state,
                        namespace,
                        unrecognized,
                    )?;
                    if end > start {
                        start = end;
                        continue;
                    }
                    start = end;
                }
                if !option_indices.contains_key(&start) {
                    extras.extend(args[start..next_option].iter().cloned());
                    start = next_option;
                }
                start = self.consume_optional(
                    parser,
                    args,
                    &pattern,
                    start,
                    &option_indices,
                    &conflicts,
                    &mut state,
                    namespace,
                    &mut extras,
                )?;
            }
        }
        let stop = self.consume_positionals(
            parser,
            args,
            &pattern,
            start,
            &mut positionals,
            &conflicts,
            &mut state,
            namespace,
            unrecognized,
        )?;
        extras.extend(args[stop..].iter().cloned());

        let required: Vec<String> = parser
            .actions
            .iter()
            .enumerate()
            .filter(|(i, a)| a.required && !state.seen.contains(i))
            .filter_map(|(_, a)| action_name(a))
            .collect();
        if !required.is_empty() {
            return Err(self.error(
                parser,
                format!(
                    "the following arguments are required: {}",
                    required.join(", ")
                ),
            ));
        }
        for (ids, required) in &parser.groups {
            if *required && !ids.iter().any(|i| state.seen_non_default.contains(i)) {
                let names: Vec<String> = ids
                    .iter()
                    .filter_map(|i| action_name(&parser.actions[*i]))
                    .collect();
                return Err(self.error(
                    parser,
                    format!("one of the arguments {} is required", names.join(" ")),
                ));
            }
        }
        Ok(extras)
    }

    #[allow(clippy::too_many_arguments)]
    fn consume_optional(
        &self,
        parser: &Parser,
        args: &[String],
        pattern: &str,
        start: usize,
        option_indices: &HashMap<usize, OptionTuple>,
        conflicts: &HashMap<usize, Vec<usize>>,
        state: &mut State,
        namespace: &mut Namespace,
        extras: &mut Vec<String>,
    ) -> Result<usize, Stop> {
        let tuple = option_indices[&start].clone();
        let mut action = tuple.action;
        let mut option_string = tuple.option_string;
        let mut explicit = tuple.explicit;
        let mut action_tuples: Vec<(usize, Vec<String>, String)> = Vec::new();
        let stop;
        loop {
            let Some(index) = action else {
                extras.push(args[start].clone());
                return Ok(start + 1);
            };
            let act = &parser.actions[index];
            if let Some(arg) = explicit.clone() {
                let count = self.match_argument(parser, act, "A")?;
                let single_dash = option_string.chars().nth(1) != Some('-');
                if count == 0 && single_dash {
                    action_tuples.push((index, Vec::new(), option_string.clone()));
                    let mut chars = arg.chars();
                    let first = chars.next().unwrap_or_default();
                    let rest: String = chars.collect();
                    let dash: String = option_string.chars().take(1).collect();
                    option_string = format!("{dash}{first}");
                    let found = parser
                        .option_string_actions()
                        .into_iter()
                        .find(|(name, _)| *name == option_string)
                        .map(|(_, i)| i);
                    match found {
                        Some(next) => {
                            action = Some(next);
                            explicit = if rest.is_empty() { None } else { Some(rest) };
                        }
                        None => {
                            return Err(self.argument_error(
                                parser,
                                act,
                                format!("ignored explicit argument {}", py::repr_str(&arg)),
                            ));
                        }
                    }
                } else if count == 1 {
                    stop = start + 1;
                    action_tuples.push((index, vec![arg], option_string.clone()));
                    break;
                } else {
                    return Err(self.argument_error(
                        parser,
                        act,
                        format!("ignored explicit argument {}", py::repr_str(&arg)),
                    ));
                }
            } else {
                let from = start + 1;
                let count =
                    self.match_argument(parser, act, &pattern[from.min(pattern.len())..])?;
                stop = from + count;
                action_tuples.push((index, args[from..stop].to_vec(), option_string.clone()));
                break;
            }
        }
        for (index, values, _) in action_tuples {
            self.take_action(
                parser,
                index,
                values,
                conflicts,
                state,
                namespace,
                &mut Vec::new(),
            )?;
        }
        Ok(stop)
    }

    #[allow(clippy::too_many_arguments)]
    fn consume_positionals(
        &self,
        parser: &Parser,
        args: &[String],
        pattern: &str,
        mut start: usize,
        positionals: &mut Vec<usize>,
        conflicts: &HashMap<usize, Vec<usize>>,
        state: &mut State,
        namespace: &mut Namespace,
        unrecognized: &mut Vec<String>,
    ) -> Result<usize, Stop> {
        let selected = &pattern[start.min(pattern.len())..];
        let counts = match_arguments_partial(parser, positionals, selected);
        let taken = counts.len();
        for (index, count) in positionals.clone().into_iter().zip(counts) {
            let values = args[start..start + count].to_vec();
            start += count;
            self.take_action(
                parser,
                index,
                values,
                conflicts,
                state,
                namespace,
                unrecognized,
            )?;
        }
        positionals.drain(..taken);
        Ok(start)
    }

    fn match_argument(
        &self,
        parser: &Parser,
        action: &Action,
        pattern: &str,
    ) -> Result<usize, Stop> {
        let re = regex::Regex::new(&format!("^{}", nargs_pattern(action))).unwrap();
        match re.captures(pattern) {
            Some(caps) => Ok(caps.get(1).map_or(0, |m| m.as_str().len())),
            None => {
                let message = match action.nargs {
                    Nargs::One => "expected one argument",
                    Nargs::Optional => "expected at most one argument",
                    Nargs::Plus => "expected at least one argument",
                    _ => "expected 0 arguments",
                };
                Err(self.argument_error(parser, action, message.to_string()))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn take_action(
        &self,
        parser: &Parser,
        index: usize,
        mut strings: Vec<String>,
        conflicts: &HashMap<usize, Vec<usize>>,
        state: &mut State,
        namespace: &mut Namespace,
        unrecognized: &mut Vec<String>,
    ) -> Result<(), Stop> {
        let action = &parser.actions[index];
        state.seen.insert(index);
        // `_get_values`
        if action.nargs != Nargs::Parser {
            if let Some(dash) = strings.iter().position(|s| s == "--") {
                strings.remove(dash);
            }
        }
        let mut is_default = false;
        let values: Value = if strings.is_empty() && action.nargs == Nargs::Optional {
            let value = if action.option_strings.is_empty() {
                is_default = true;
                action.default.clone().unwrap_or(Value::Null)
            } else {
                action.konst.clone()
            };
            if let Value::String(text) = &value {
                let converted = self.get_value(parser, action, text)?;
                self.check_value(parser, action, text)?;
                converted
            } else {
                value
            }
        } else if strings.is_empty()
            && action.nargs == Nargs::Star
            && action.option_strings.is_empty()
        {
            match &action.default {
                Some(v) if !v.is_null() => {
                    is_default = true;
                    v.clone()
                }
                _ => json!([]),
            }
        } else if strings.len() == 1 && matches!(action.nargs, Nargs::One | Nargs::Optional) {
            let value = self.get_value(parser, action, &strings[0])?;
            self.check_value(parser, action, &strings[0])?;
            value
        } else if action.nargs == Nargs::Parser {
            self.check_value(parser, action, &strings[0])?;
            json!(strings)
        } else {
            let mut out = Vec::new();
            for s in &strings {
                out.push(self.get_value(parser, action, s)?);
            }
            for s in &strings {
                self.check_value(parser, action, s)?;
            }
            Value::Array(out)
        };

        if !is_default {
            state.seen_non_default.insert(index);
            for other in conflicts.get(&index).into_iter().flatten() {
                if state.seen_non_default.contains(other) {
                    let name = action_name(&parser.actions[*other]).unwrap_or_default();
                    return Err(self.argument_error(
                        parser,
                        action,
                        format!("not allowed with argument {name}"),
                    ));
                }
            }
        }

        let dest = action.dest.unwrap_or_default().to_string();
        match action.act {
            Act::Help => return Err(Stop::Help(format_help(parser, self.width))),
            Act::Version => return Err(Stop::Version),
            Act::Store(_) => {
                namespace.insert(dest, values);
            }
            Act::StoreConst | Act::StoreTrue | Act::StoreFalse => {
                namespace.insert(dest, action.konst.clone());
            }
            Act::Append => {
                let mut items = match namespace.get(&dest) {
                    Some(Value::Array(items)) => items.clone(),
                    _ => Vec::new(),
                };
                items.push(values);
                namespace.insert(dest, Value::Array(items));
            }
            Act::SubParsers => {
                let name = strings[0].clone();
                namespace.insert(dest, json!(name));
                let sub = parser
                    .sub(&name)
                    .expect("하위 명령은 choices 검사를 지났어요");
                let (sub_namespace, sub_extras) = self.parse_known_args(sub, &strings[1..])?;
                for (key, value) in sub_namespace {
                    namespace.insert(key, value);
                }
                unrecognized.extend(sub_extras);
            }
        }
        Ok(())
    }

    fn get_value(&self, parser: &Parser, action: &Action, text: &str) -> Result<Value, Stop> {
        let ty = action.ty();
        convert(ty, text).ok_or_else(|| {
            let name = match ty {
                Ty::Int => "int",
                Ty::Float => "float",
                Ty::Str => "str",
            };
            self.argument_error(
                parser,
                action,
                format!("invalid {name} value: {}", py::repr_str(text)),
            )
        })
    }

    fn check_value(&self, parser: &Parser, action: &Action, text: &str) -> Result<(), Stop> {
        let choices: Vec<&str> = if action.act == Act::SubParsers {
            parser.subs.iter().map(|s| s.name).collect()
        } else if let Some(choices) = &action.choices {
            choices.clone()
        } else {
            return Ok(());
        };
        if choices.contains(&text) {
            return Ok(());
        }
        let listed: Vec<String> = choices.iter().map(|c| py::repr_str(c)).collect();
        Err(self.argument_error(
            parser,
            action,
            format!(
                "invalid choice: {} (choose from {})",
                py::repr_str(text),
                listed.join(", ")
            ),
        ))
    }
}

struct State {
    seen: HashSet<usize>,
    seen_non_default: HashSet<usize>,
}

/// argparse `_get_nargs_pattern` (옵션은 `-`를 지운 꼴).
fn nargs_pattern(action: &Action) -> String {
    let pattern = match action.nargs {
        Nargs::One => "(-*A-*)",
        Nargs::Optional => "(-*A?-*)",
        Nargs::Star => "(-*[A-]*)",
        Nargs::Plus => "(-*A[A-]*)",
        Nargs::Parser => "(-*A[-AO]*)",
        Nargs::Zero => "(-*-*)",
    };
    if action.option_strings.is_empty() {
        pattern.to_string()
    } else {
        pattern.replace("-*", "").replace('-', "")
    }
}

fn match_arguments_partial(parser: &Parser, positionals: &[usize], pattern: &str) -> Vec<usize> {
    for end in (1..=positionals.len()).rev() {
        let joined: String = positionals[..end]
            .iter()
            .map(|i| nargs_pattern(&parser.actions[*i]))
            .collect();
        let re = regex::Regex::new(&format!("^{joined}")).unwrap();
        if let Some(caps) = re.captures(pattern) {
            return (1..caps.len())
                .map(|g| caps.get(g).map_or(0, |m| m.as_str().len()))
                .collect();
        }
    }
    Vec::new()
}

/// 파이썬 `int()` · `float()`가 받는 글자를 같은 값으로 바꿔요. 아라비아 숫자가 아닌 숫자는 받지 않아요(D-32).
/// 무한대 · NaN(`inf` · `nan`, 넘치는 `1e400`)은 JSON 숫자로 못 써서 `"inf"` · `"-inf"` · `"nan"` 글자로 둬요([`float_value`]).
pub fn convert(ty: Ty, value: &str) -> Option<Value> {
    if ty == Ty::Str {
        return Some(json!(value));
    }
    // 숫자 밑줄 규칙(`1_000`)은 int · float에만 써요. 글자 값의 밑줄(`pixel_tablet`)은 그대로예요.
    let clean = strip_underscores(py::strip(value))?;
    match ty {
        Ty::Str => unreachable!(),
        Ty::Int => {
            let digits = clean.strip_prefix(['+', '-']).unwrap_or(&clean);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            clean.parse::<i64>().ok().map(|n| json!(n))
        }
        Ty::Float => {
            let lower = clean.to_ascii_lowercase();
            let (sign, word) = match lower.strip_prefix('-') {
                Some(rest) => ("-", rest),
                None => ("", lower.strip_prefix('+').unwrap_or(&lower)),
            };
            if matches!(word, "inf" | "infinity") {
                return Some(json!(format!("{sign}inf")));
            }
            if word == "nan" {
                return Some(json!("nan"));
            }
            let ok = clean
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'));
            if !ok {
                return None;
            }
            let f = clean.parse::<f64>().ok()?;
            Some(if f.is_finite() {
                json!(f)
            } else if f > 0.0 {
                json!("inf")
            } else {
                json!("-inf")
            })
        }
    }
}

/// [`convert`]가 만든 float 값(숫자 또는 `"inf"` · `"-inf"` · `"nan"`)을 f64로.
pub fn float_value(value: &Value) -> Option<f64> {
    match value {
        Value::String(s) => match s.as_str() {
            "inf" => Some(f64::INFINITY),
            "-inf" => Some(f64::NEG_INFINITY),
            "nan" => Some(f64::NAN),
            _ => None,
        },
        other => other.as_f64(),
    }
}

/// 숫자 사이의 밑줄 하나만 받아 지워요 (파이썬 `int("1_000")`).
fn strip_underscores(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'_' {
            let before = i > 0 && bytes[i - 1].is_ascii_digit();
            let after = bytes.get(i + 1).is_some_and(|c| c.is_ascii_digit());
            if !(before && after) {
                return None;
            }
        }
    }
    Some(text.replace('_', ""))
}

// ─────────────────────────────── 도움말 · usage ───────────────────────────────

/// argparse `HelpFormatter`의 폭: `shutil.get_terminal_size().columns - 2`.
/// `COLUMNS` 환경 변수가 양의 정수면 그 값, 아니면 stdout 터미널 폭, 터미널이 아니면 80이에요.
pub fn terminal_width() -> usize {
    let from_env = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| convert(Ty::Int, &v))
        .and_then(|v| v.as_i64())
        .filter(|n| *n > 0);
    let columns = from_env.unwrap_or_else(|| {
        let mut size: libc::winsize = unsafe { std::mem::zeroed() };
        // SAFETY: TIOCGWINSZ는 넘긴 winsize만 채워요.
        let ok = unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut size) } == 0;
        if ok {
            i64::from(size.ws_col)
        } else {
            80
        }
    });
    usize::try_from(columns - 2).unwrap_or(0)
}

fn len(s: &str) -> usize {
    s.chars().count()
}

fn spaces(n: usize) -> String {
    " ".repeat(n)
}

fn metavar_of(parser: &Parser, action: &Action, default: &str) -> String {
    if let Some(m) = action.metavar {
        m.to_string()
    } else if action.act == Act::SubParsers {
        let names: Vec<&str> = parser.subs.iter().map(|s| s.name).collect();
        format!("{{{}}}", names.join(","))
    } else if let Some(choices) = &action.choices {
        format!("{{{}}}", choices.join(","))
    } else {
        default.to_string()
    }
}

fn format_args(parser: &Parser, action: &Action, default: &str) -> String {
    let m = metavar_of(parser, action, default);
    match action.nargs {
        Nargs::One => m,
        Nargs::Optional => format!("[{m}]"),
        Nargs::Star => format!("[{m} ...]"),
        Nargs::Plus => format!("{m} [{m} ...]"),
        Nargs::Parser => format!("{m} ..."),
        Nargs::Zero => String::new(),
    }
}

fn default_metavar(action: &Action) -> String {
    let dest = action.dest.unwrap_or_default();
    if action.option_strings.is_empty() {
        dest.to_string()
    } else {
        dest.to_uppercase()
    }
}

fn format_actions_usage(parser: &Parser, actions: &[usize]) -> String {
    let mut group_actions: HashSet<usize> = HashSet::new();
    let mut inserts: HashMap<usize, String> = HashMap::new();
    for (ids, required) in &parser.groups {
        let Some(start) = actions.iter().position(|a| *a == ids[0]) else {
            continue;
        };
        let end = start + ids.len();
        if end <= actions.len() && actions[start..end] == ids[..] {
            group_actions.extend(ids.iter().copied());
            let (open, close) = if *required { ("(", ")") } else { ("[", "]") };
            match inserts.get_mut(&start) {
                Some(s) => s.push_str(&format!(" {open}")),
                None => {
                    inserts.insert(start, open.to_string());
                }
            }
            match inserts.get_mut(&end) {
                Some(s) => s.push_str(close),
                None => {
                    inserts.insert(end, close.to_string());
                }
            }
            for i in start + 1..end {
                inserts.insert(i, "|".to_string());
            }
        }
    }

    let mut parts: Vec<String> = Vec::new();
    for index in actions {
        let action = &parser.actions[*index];
        if action.option_strings.is_empty() {
            let mut part = format_args(parser, action, &default_metavar(action));
            if group_actions.contains(index) && part.starts_with('[') && part.ends_with(']') {
                part = part[1..part.len() - 1].to_string();
            }
            parts.push(part);
        } else {
            let option_string = action.option_strings[0];
            let mut part = if action.nargs == Nargs::Zero {
                option_string.to_string()
            } else {
                format!(
                    "{option_string} {}",
                    format_args(parser, action, &default_metavar(action))
                )
            };
            if !action.required && !group_actions.contains(index) {
                part = format!("[{part}]");
            }
            parts.push(part);
        }
    }
    let mut keys: Vec<usize> = inserts.keys().copied().collect();
    keys.sort_unstable_by(|a, b| b.cmp(a));
    for k in keys {
        parts.insert(k.min(parts.len()), inserts[&k].clone());
    }
    let text = parts.join(" ");
    let text = regex_replace(r"([\[(]) ", &text, "$1");
    let text = regex_replace(r" ([\])])", &text, "$1");
    let text = regex_replace(r"[\[(] *[\])]", &text, "");
    let text = regex_replace(r"\(([^|]*)\)", &text, "$1");
    text.trim().to_string()
}

fn regex_replace(pattern: &str, text: &str, with: &str) -> String {
    regex::Regex::new(pattern)
        .unwrap()
        .replace_all(text, with)
        .into_owned()
}

/// argparse `format_usage()`: `usage: ...\n`.
pub fn format_usage(parser: &Parser, width: usize) -> String {
    let mut out = usage_block(parser, width, 0);
    // format_help의 `strip('\n') + '\n'`
    while out.ends_with('\n') {
        out.pop();
    }
    out.push('\n');
    out
}

fn usage_block(parser: &Parser, width: usize, current_indent: usize) -> String {
    let prefix = "usage: ";
    let prog = parser.prog.as_str();
    let optionals: Vec<usize> = (0..parser.actions.len())
        .filter(|i| !parser.actions[*i].option_strings.is_empty())
        .collect();
    let positionals: Vec<usize> = (0..parser.actions.len())
        .filter(|i| parser.actions[*i].option_strings.is_empty())
        .collect();
    let all: Vec<usize> = optionals.iter().chain(&positionals).copied().collect();
    let action_usage = format_actions_usage(parser, &all);
    let mut usage = [prog, action_usage.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");

    let text_width = width as isize - current_indent as isize;
    if (len(prefix) + len(&usage)) as isize > text_width {
        let part_re = FancyRegex::new(r"\(.*?\)+(?=\s|$)|\[.*?\]+(?=\s|$)|\S+").unwrap();
        let find = |s: &str| -> Vec<String> {
            part_re
                .find_iter(s)
                .filter_map(Result::ok)
                .map(|m| m.as_str().to_string())
                .collect()
        };
        let opt_parts = find(&format_actions_usage(parser, &optionals));
        let pos_parts = find(&format_actions_usage(parser, &positionals));

        let get_lines = |parts: &[String], indent: &str, prefix: Option<&str>| -> Vec<String> {
            let mut lines: Vec<String> = Vec::new();
            let mut line: Vec<String> = Vec::new();
            let mut line_len: isize = match prefix {
                Some(p) => len(p) as isize - 1,
                None => len(indent) as isize - 1,
            };
            for part in parts {
                if line_len + 1 + len(part) as isize > text_width && !line.is_empty() {
                    lines.push(format!("{indent}{}", line.join(" ")));
                    line.clear();
                    line_len = len(indent) as isize - 1;
                }
                line.push(part.clone());
                line_len += len(part) as isize + 1;
            }
            if !line.is_empty() {
                lines.push(format!("{indent}{}", line.join(" ")));
            }
            if prefix.is_some() {
                if let Some(first) = lines.first_mut() {
                    *first = first.chars().skip(len(indent)).collect();
                }
            }
            lines
        };

        let lines: Vec<String> = if (len(prefix) + len(prog)) as f64 <= 0.75 * text_width as f64 {
            let indent = spaces(len(prefix) + len(prog) + 1);
            if !opt_parts.is_empty() {
                let mut first = vec![prog.to_string()];
                first.extend(opt_parts.iter().cloned());
                let mut lines = get_lines(&first, &indent, Some(prefix));
                lines.extend(get_lines(&pos_parts, &indent, None));
                lines
            } else if !pos_parts.is_empty() {
                let mut first = vec![prog.to_string()];
                first.extend(pos_parts.iter().cloned());
                get_lines(&first, &indent, Some(prefix))
            } else {
                vec![prog.to_string()]
            }
        } else {
            let indent = spaces(len(prefix));
            let parts: Vec<String> = opt_parts.iter().chain(&pos_parts).cloned().collect();
            let mut lines = get_lines(&parts, &indent, None);
            if lines.len() > 1 {
                lines = get_lines(&opt_parts, &indent, None);
                lines.extend(get_lines(&pos_parts, &indent, None));
            }
            let mut all = vec![prog.to_string()];
            all.extend(lines);
            all
        };
        usage = lines.join("\n");
    }
    format!("{prefix}{usage}\n\n")
}

fn format_invocation(parser: &Parser, action: &Action) -> String {
    if action.option_strings.is_empty() {
        return metavar_of(parser, action, &default_metavar(action));
    }
    if action.nargs == Nargs::Zero {
        return action.option_strings.join(", ");
    }
    let args = format_args(parser, action, &default_metavar(action));
    action
        .option_strings
        .iter()
        .map(|s| format!("{s} {args}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// 도움말의 한 줄 묶음(액션 하나 또는 하위 명령 이름 하나).
struct Item {
    header: String,
    help: Option<&'static str>,
    indent: usize,
    children: Vec<Item>,
}

/// argparse `format_help()`.
pub fn format_help(parser: &Parser, width: usize) -> String {
    let max_help_position = 24.min((width as isize - 20).max(4) as usize);

    // 섹션: 자리 인자 → 옵션 (argparse 기본 두 묶음)
    let make_item = |index: usize| -> Item {
        let action = &parser.actions[index];
        let children = if action.act == Act::SubParsers {
            parser
                .subs
                .iter()
                .filter(|s| s.help.is_some())
                .map(|s| Item {
                    header: s.name.to_string(),
                    help: s.help,
                    indent: 4,
                    children: Vec::new(),
                })
                .collect()
        } else {
            Vec::new()
        };
        Item {
            header: format_invocation(parser, action),
            help: action.help,
            indent: 2,
            children,
        }
    };
    let positional: Vec<Item> = (0..parser.actions.len())
        .filter(|i| parser.actions[*i].option_strings.is_empty())
        .map(make_item)
        .collect();
    let optional: Vec<Item> = (0..parser.actions.len())
        .filter(|i| !parser.actions[*i].option_strings.is_empty())
        .map(make_item)
        .collect();

    let mut action_max_length = 0usize;
    for item in positional.iter().chain(&optional) {
        action_max_length = action_max_length.max(len(&item.header) + item.indent);
        for child in &item.children {
            action_max_length = action_max_length.max(len(&child.header) + child.indent);
        }
    }
    let help_position = (action_max_length + 2).min(max_help_position);

    fn format_item(item: &Item, help_position: usize, width: usize, out: &mut String) {
        let help_width = (width as isize - help_position as isize).max(11) as usize;
        let action_width = help_position as isize - item.indent as isize - 2;
        let indent = spaces(item.indent);
        let mut indent_first = 0;
        match item.help.filter(|h| !h.is_empty()) {
            None => {
                out.push_str(&format!("{indent}{}\n", item.header));
            }
            Some(help) => {
                if len(&item.header) as isize <= action_width {
                    let pad = (action_width as usize).saturating_sub(len(&item.header));
                    out.push_str(&format!("{indent}{}{}  ", item.header, spaces(pad)));
                } else {
                    out.push_str(&format!("{indent}{}\n", item.header));
                    indent_first = help_position;
                }
                let lines = split_lines(help, help_width);
                if let Some(first) = lines.first() {
                    out.push_str(&format!("{}{first}\n", spaces(indent_first)));
                }
                for line in lines.iter().skip(1) {
                    out.push_str(&format!("{}{line}\n", spaces(help_position)));
                }
            }
        }
        for child in &item.children {
            format_item(child, help_position, width, out);
        }
    }

    let mut help = usage_block(parser, width, 0);
    if let Some(description) = parser.description {
        let text_width = (width as isize).max(11) as usize;
        help.push_str(&fill(description, text_width, ""));
        help.push_str("\n\n");
    }
    for (heading, items) in [
        ("positional arguments", &positional),
        ("optional arguments", &optional),
    ] {
        let mut body = String::new();
        for item in items {
            format_item(item, help_position, width, &mut body);
        }
        if !body.is_empty() {
            help.push_str(&format!("\n{heading}:\n{body}\n"));
        }
    }
    let collapsed = regex_replace(r"\n\n\n+", &help, "\n\n");
    let trimmed = collapsed.trim_matches('\n');
    format!("{trimmed}\n")
}

// ─────────────────────────────── textwrap ───────────────────────────────

/// argparse `_split_lines`: ASCII 공백을 한 칸으로 줄이고 `textwrap.wrap`.
fn split_lines(text: &str, width: usize) -> Vec<String> {
    let collapsed = regex_replace(r"[\t\n\x0b\x0c\r ]+", text, " ");
    wrap(py::strip(&collapsed), width, "", "")
}

fn fill(text: &str, width: usize, indent: &str) -> String {
    let collapsed = regex_replace(r"[\t\n\x0b\x0c\r ]+", text, " ");
    wrap(py::strip(&collapsed), width, indent, indent).join("\n")
}

/// 파이썬 `textwrap.TextWrapper.wordsep_re`로 나눈 조각.
fn split_chunks(text: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<FancyRegex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        let ws = r"[\t\n\x0b\x0c\r ]";
        let nws = r"[^\t\n\x0b\x0c\r ]";
        let wp = r#"[\w!"'&.,?]"#;
        let lt = r"[^\d\W]";
        let pattern = format!(
            "({ws}+|(?<={wp})-{{2,}}(?=\\w)|{nws}+?(?:-(?:(?<={lt}{{2}}-)|(?<={lt}-{lt}-))(?={lt}-?{lt})|(?={ws}|\\z)|(?<={wp})(?=-{{2,}}\\w)))"
        );
        FancyRegex::new(&pattern).unwrap()
    });
    // re.split: 맞은 조각과 그 사이 글자를 차례로, 빈 것은 빼요.
    let mut chunks = Vec::new();
    let mut last = 0;
    for m in re.find_iter(text).filter_map(Result::ok) {
        if m.start() > last {
            chunks.push(text[last..m.start()].to_string());
        }
        if !m.as_str().is_empty() {
            chunks.push(m.as_str().to_string());
        }
        last = m.end();
    }
    if last < text.len() {
        chunks.push(text[last..].to_string());
    }
    chunks
}

/// `textwrap.wrap(text, width, initial_indent, subsequent_indent)` (나머지 설정은 기본값).
fn wrap(text: &str, width: usize, initial_indent: &str, subsequent_indent: &str) -> Vec<String> {
    let mut chunks = split_chunks(text);
    chunks.reverse();
    let mut lines: Vec<String> = Vec::new();
    let is_blank = |s: &str| py::strip(s).is_empty();
    while !chunks.is_empty() {
        let mut cur_line: Vec<String> = Vec::new();
        let mut cur_len = 0usize;
        let indent = if lines.is_empty() {
            initial_indent
        } else {
            subsequent_indent
        };
        let line_width = width as isize - len(indent) as isize;
        if is_blank(chunks.last().unwrap()) && !lines.is_empty() {
            chunks.pop();
        }
        while let Some(chunk) = chunks.pop_if(|last| (cur_len + len(last)) as isize <= line_width) {
            cur_len += len(&chunk);
            cur_line.push(chunk);
        }
        if let Some(word) = chunks.pop_if(|last| len(last) as isize > line_width) {
            // _handle_long_word
            let space_left = if line_width < 1 {
                1
            } else {
                (line_width - cur_len as isize).max(0) as usize
            };
            let head: String = word.chars().take(space_left).collect();
            let tail: String = word.chars().skip(space_left).collect();
            cur_line.push(head);
            chunks.push(tail);
        }
        if cur_line.last().is_some_and(|s| is_blank(s)) {
            cur_line.pop();
        }
        if !cur_line.is_empty() {
            lines.push(format!("{indent}{}", cur_line.concat()));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_number_rules() {
        assert_eq!(convert(Ty::Int, " 1_000 "), Some(json!(1000)));
        assert_eq!(convert(Ty::Int, "1__0"), None);
        assert_eq!(convert(Ty::Float, "2"), Some(json!(2.0)));
        assert_eq!(convert(Ty::Float, ".5"), Some(json!(0.5)));
        assert_eq!(convert(Ty::Float, "inf"), Some(json!("inf")));
        assert_eq!(convert(Ty::Float, "-Infinity"), Some(json!("-inf")));
        assert_eq!(convert(Ty::Float, "NaN"), Some(json!("nan")));
        assert_eq!(convert(Ty::Float, "1e400"), Some(json!("inf")));
        assert_eq!(convert(Ty::Float, "in_f"), None);
    }

    #[test]
    fn textwrap_chunks_like_python() {
        assert_eq!(
            split_chunks("Look, goof-ball -- use the -b option!"),
            vec![
                "Look,", " ", "goof-", "ball", " ", "--", " ", "use", " ", "the", " ", "-b", " ",
                "option!"
            ]
        );
    }
}
