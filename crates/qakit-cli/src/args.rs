//! 인자 읽기: argparse 규칙 검사 → clap 파싱 → argparse와 같은 모양의 결과(Namespace).
//!
//! clap과 argparse는 받는 입력이 조금 달라요. 예를 들어 argparse는 하위 명령 뒤에 온 `--s`도 맨 위 옵션
//! (`--slim` · `--secrets`)과 견줘 모호하다고 멈추고, 자리 인자가 옵션 사이에 나뉘어 오면 뒤쪽을 받지 않아요.
//! 지금 오류인 입력이 계속 오류이게(R3) clap에 넘기기 전에 [`check`]가 argparse 규칙대로 걸러요.
//! 걸린 입력은 [`Reject`]로 돌려주고, 이식하는 동안에는 파이썬 qakit이 그 입력을 받아 같은 오류 문구를 내요(D-2).

use clap::parser::ValueSource;
use clap::{Arg, ArgAction, ArgGroup, ArgMatches, Command};
use serde_json::{json, Map, Value};

use crate::spec::{Cmd, Default, Kind, Nargs, Opt, Ty};
use qakit_core::py;

/// 파이썬에 넘길 입력. 어떤 까닭이든 파이썬이 같은 결과(오류 문구 · 도움말)를 내요.
#[derive(Debug, PartialEq, Eq)]
pub enum Reject {
    /// argparse가 오류로 멈추는 입력이에요.
    Error(String),
    /// `-h` · `--help`. 이식하는 동안 도움말은 파이썬 문구로 내요.
    Help,
    /// 이 검사가 따라 하지 않는 argparse 규칙(`--`, 붙여 쓴 짧은 옵션 묶음 등)이에요.
    Unsupported(String),
}

/// 인자를 읽은 결과.
#[derive(Debug)]
pub enum Parsed {
    /// `--version`을 만났어요. 그 앞의 인자에는 오류가 없어요.
    Version,
    /// argparse `vars(Namespace)`와 같은 키 · 값이에요. 하위 명령 함수 이름은 `func`예요.
    Namespace(Map<String, Value>),
}

pub fn parse(tree: &Cmd, args: &[String]) -> Result<Parsed, Reject> {
    if check(tree, args)? {
        return Ok(Parsed::Version);
    }
    let matches = to_clap(tree, true)
        .try_get_matches_from(std::iter::once("qakit".to_string()).chain(args.iter().cloned()))
        .map_err(|e| Reject::Unsupported(format!("clap: {}", e.kind())))?;
    Ok(Parsed::Namespace(namespace(tree, &matches)?))
}

// ─────────────────────────────── argparse 규칙 검사 ───────────────────────────────

/// 토큰 하나를 argparse `_parse_optional`처럼 나눈 결과.
#[derive(Debug)]
enum Tok<'a> {
    Positional,
    Option(&'a Opt, Option<String>),
    Help,
    Version,
    Unknown,
    /// 첫 `--`. 그 뒤 토큰은 모두 자리 인자예요.
    Dash,
}

/// 그 명령이 받는 옵션 문자열 목록. argparse처럼 `-h` · `--help`(와 맨 위 `--version`)를 넣어요.
/// 옵션 문자열 하나: (문자열, 표의 옵션, 표에 없는 옵션이면 `help` · `version`).
type OptionString<'a> = (String, Option<&'a Opt>, &'static str);

fn option_strings(cmd: &Cmd, top: bool) -> Vec<OptionString<'_>> {
    let mut out: Vec<OptionString<'_>> =
        vec![("-h".into(), None, "help"), ("--help".into(), None, "help")];
    if top {
        out.push(("--version".into(), None, "version"));
    }
    for opt in &cmd.opts {
        for long in &opt.longs {
            out.push((format!("--{long}"), Some(opt), ""));
        }
        if let Some(short) = opt.short {
            out.push((format!("-{short}"), Some(opt), ""));
        }
    }
    out
}

fn is_negative_number(token: &str) -> bool {
    let Some(rest) = token.strip_prefix('-') else {
        return false;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match rest.split_once('.') {
        None => digits(rest),
        Some((whole, frac)) => {
            (whole.is_empty() || whole.bytes().all(|b| b.is_ascii_digit())) && digits(frac)
        }
    }
}

fn classify<'a>(cmd: &'a Cmd, top: bool, token: &str) -> Result<Tok<'a>, Reject> {
    if token.is_empty() || !token.starts_with('-') {
        return Ok(Tok::Positional);
    }
    let strings = option_strings(cmd, top);
    let found = |s: &str| strings.iter().find(|(name, _, _)| name == s);
    let to_tok =
        |entry: &(String, Option<&'a Opt>, &'static str), explicit: Option<String>| match entry {
            (_, Some(opt), _) => Tok::Option(opt, explicit),
            (_, None, "version") => Tok::Version,
            _ => Tok::Help,
        };
    if let Some(entry) = found(token) {
        return Ok(to_tok(entry, None));
    }
    if token.chars().count() == 1 {
        return Ok(Tok::Positional);
    }
    if let Some((name, value)) = token.split_once('=') {
        if let Some(entry) = found(name) {
            return Ok(to_tok(entry, Some(value.to_string())));
        }
    }
    // 줄여 쓴 옵션 (argparse `_get_option_tuples`).
    let mut matches: Vec<(&OptionString<'a>, Option<String>)> = Vec::new();
    if token.starts_with("--") {
        let (prefix, explicit) = match token.split_once('=') {
            Some((p, v)) => (p, Some(v.to_string())),
            None => (token, None),
        };
        for entry in &strings {
            if entry.0.starts_with(prefix) {
                matches.push((entry, explicit.clone()));
            }
        }
    } else {
        let short_prefix: String = token.chars().take(2).collect();
        let short_explicit: String = token.chars().skip(2).collect();
        for entry in &strings {
            if entry.0 == short_prefix {
                matches.push((entry, Some(short_explicit.clone())));
            } else if entry.0.starts_with(token) {
                matches.push((entry, None));
            }
        }
    }
    if matches.len() > 1 {
        let names: Vec<&str> = matches.iter().map(|(e, _)| e.0.as_str()).collect();
        return Err(Reject::Error(format!(
            "ambiguous option: {token} could match {}",
            names.join(", ")
        )));
    }
    if let Some((entry, explicit)) = matches.pop() {
        // 짧은 옵션 뒤에 붙은 글자는 값이거나(값을 받는 옵션) 붙여 쓴 옵션 묶음이에요. 묶음은 따라 하지 않아요.
        return Ok(to_tok(entry, explicit));
    }
    if is_negative_number(token) || token.contains(' ') {
        return Ok(Tok::Positional);
    }
    Ok(Tok::Unknown)
}

/// argparse가 받는 입력인지 봐요. `--version`을 오류 없이 만나면 `true`예요.
pub fn check(tree: &Cmd, args: &[String]) -> Result<bool, Reject> {
    walk(tree, true, args)
}

fn walk(cmd: &Cmd, top: bool, tokens: &[String]) -> Result<bool, Reject> {
    // argparse는 읽기 전에 남은 토큰을 모두 이 명령의 옵션과 견줘서, 모호한 줄임은 어디에 있든 오류예요.
    // 첫 `--` 뒤는 견주지 않고 모두 자리 인자로 봐요.
    let dash_at = tokens.iter().position(|t| t == "--");
    let kinds: Vec<Tok> = tokens
        .iter()
        .enumerate()
        .map(|(n, t)| match dash_at {
            Some(d) if n == d => Ok(Tok::Dash),
            Some(d) if n > d => Ok(Tok::Positional),
            _ => classify(cmd, top, t),
        })
        .collect::<Result<_, _>>()?;
    let mut seen: Vec<&str> = Vec::new();
    let mut unknown = false;
    let mut chunk_done = false;
    let mut positional_count = 0usize;
    let mut i = 0;
    while i < tokens.len() {
        match &kinds[i] {
            Tok::Help => return Err(Reject::Help),
            Tok::Version => {
                if matches!(&kinds[i], Tok::Version) && tokens[i].contains('=') {
                    return Err(Reject::Error("--version: ignored explicit argument".into()));
                }
                return Ok(true);
            }
            Tok::Unknown => {
                unknown = true;
                i += 1;
            }
            Tok::Option(first, first_explicit) => {
                // 짧은 옵션 묶음(`-fn5`)은 argparse처럼 앞에서부터 한 글자씩 옵션으로 읽어요.
                let single_dash = !tokens[i].starts_with("--");
                let mut opt: &Opt = first;
                let mut explicit = first_explicit.clone();
                loop {
                    mark_seen(cmd, &mut seen, opt)?;
                    match &opt.kind {
                        Kind::True | Kind::False | Kind::Const(_) => {
                            let Some(rest) = explicit.take() else { break };
                            if !single_dash {
                                return Err(Reject::Error(format!(
                                    "{}: ignored explicit argument",
                                    tokens[i]
                                )));
                            }
                            let mut chars = rest.chars();
                            let Some(c) = chars.next() else {
                                return Err(Reject::Unsupported(format!("{}: 빈 값", tokens[i])));
                            };
                            if c == 'h' {
                                return Err(Reject::Help);
                            }
                            let Some(next) = cmd.find_short(c) else {
                                return Err(Reject::Error(format!(
                                    "{}: ignored explicit argument",
                                    tokens[i]
                                )));
                            };
                            let after: String = chars.collect();
                            opt = next;
                            explicit = if after.is_empty() { None } else { Some(after) };
                        }
                        Kind::Value(_) | Kind::Append => {
                            let value = match explicit.take() {
                                Some(v) => v,
                                None => match kinds.get(i + 1) {
                                    Some(Tok::Positional) => {
                                        i += 1;
                                        tokens[i].clone()
                                    }
                                    _ => {
                                        return Err(Reject::Error(format!(
                                            "{}: expected one argument",
                                            tokens[i]
                                        )))
                                    }
                                },
                            };
                            check_value(opt, &value)?;
                            break;
                        }
                        Kind::Optional(_) => {
                            if let Some(v) = explicit.take() {
                                check_value(opt, &v)?;
                            } else {
                                // 다음이 옵션이거나 `--`면 argparse처럼 값 없이(const) 끝나요.
                                if let Some(Tok::Positional) = kinds.get(i + 1) {
                                    i += 1;
                                    check_value(opt, &tokens[i])?;
                                }
                            }
                            break;
                        }
                    }
                }
                i += 1;
            }
            Tok::Positional | Tok::Dash => {
                if !cmd.subs.is_empty() {
                    let found = if matches!(kinds[i], Tok::Dash) {
                        None
                    } else {
                        cmd.sub(&tokens[i])
                    };
                    let Some(sub) = found else {
                        return Err(Reject::Error(format!("invalid choice: {}", tokens[i])));
                    };
                    let version = walk(sub, false, &tokens[i + 1..])?;
                    if unknown {
                        return Err(Reject::Error("unrecognized arguments".into()));
                    }
                    return finish(cmd, &seen, 0, true).map(|_| version);
                }
                if chunk_done {
                    return Err(Reject::Error(format!(
                        "unrecognized arguments: {}",
                        tokens[i]
                    )));
                }
                let mut count = 0;
                while i < tokens.len() && matches!(kinds[i], Tok::Positional | Tok::Dash) {
                    if matches!(kinds[i], Tok::Dash) {
                        i += 1;
                        continue;
                    }
                    if let Some(choices) = cmd.pos.as_ref().and_then(|p| p.choices.as_ref()) {
                        if !choices.contains(&tokens[i].as_str()) {
                            return Err(Reject::Error(format!("invalid choice: {}", tokens[i])));
                        }
                    }
                    count += 1;
                    i += 1;
                }
                let limit = match cmd.pos.as_ref().map(|p| p.nargs) {
                    None => 0,
                    Some(Nargs::One) | Some(Nargs::Optional) => 1,
                    Some(Nargs::Star) | Some(Nargs::Plus) => usize::MAX,
                };
                if count > limit {
                    return Err(Reject::Error("unrecognized arguments".into()));
                }
                positional_count = count;
                chunk_done = true;
            }
        }
    }
    if unknown {
        return Err(Reject::Error("unrecognized arguments".into()));
    }
    finish(cmd, &seen, positional_count, false).map(|_| false)
}

/// 옵션 하나를 봤다고 적어요. 함께 쓸 수 없는 묶음의 다른 옵션을 이미 봤으면 오류예요.
fn mark_seen<'a>(cmd: &Cmd, seen: &mut Vec<&'a str>, opt: &'a Opt) -> Result<(), Reject> {
    for (group, _) in &cmd.groups {
        if group.contains(&opt.id) {
            if let Some(other) = seen.iter().find(|s| group.contains(s) && **s != opt.id) {
                return Err(Reject::Error(format!(
                    "{}: not allowed with {other}",
                    opt.id
                )));
            }
        }
    }
    seen.push(opt.id);
    Ok(())
}

/// 다 읽은 뒤의 검사: 꼭 있어야 하는 자리 인자 · 하위 명령 · 옵션 · 묶음.
fn finish(cmd: &Cmd, seen: &[&str], positional_count: usize, has_sub: bool) -> Result<(), Reject> {
    if !cmd.subs.is_empty() && !has_sub {
        return Err(Reject::Error(
            "the following arguments are required: command".into(),
        ));
    }
    if let Some(pos) = &cmd.pos {
        if matches!(pos.nargs, Nargs::One | Nargs::Plus) && positional_count == 0 {
            return Err(Reject::Error(format!(
                "the following arguments are required: {}",
                pos.dest
            )));
        }
    }
    for opt in &cmd.opts {
        if opt.required && !seen.contains(&opt.id) {
            return Err(Reject::Error(format!(
                "the following arguments are required: --{}",
                opt.id
            )));
        }
    }
    for (group, required) in &cmd.groups {
        if *required && !group.iter().any(|id| seen.contains(id)) {
            return Err(Reject::Error("one of the arguments is required".into()));
        }
    }
    Ok(())
}

fn check_value(opt: &Opt, value: &str) -> Result<(), Reject> {
    if let Kind::Value(ty) = opt.kind {
        convert(ty, value)
            .ok_or_else(|| Reject::Error(format!("--{}: invalid value: {value}", opt.id)))?;
    }
    if let Some(choices) = &opt.choices {
        if !choices.contains(&value) {
            return Err(Reject::Error(format!(
                "--{}: invalid choice: {value}",
                opt.id
            )));
        }
    }
    Ok(())
}

/// 파이썬 `int()` · `float()`가 받는 글자를 같은 값으로 바꿔요. 무한대 · NaN은 받지 않아요(JSON에 못 써요).
fn convert(ty: Ty, value: &str) -> Option<Value> {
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
            if lower.contains("inf") || lower.contains("nan") {
                return None;
            }
            let ok = clean
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'));
            if !ok {
                return None;
            }
            clean
                .parse::<f64>()
                .ok()
                .filter(|f| f.is_finite())
                .map(|f| json!(f))
        }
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

// ─────────────────────────────── clap 트리 ───────────────────────────────

fn to_clap(cmd: &Cmd, top: bool) -> Command {
    let mut command = Command::new(cmd.name)
        .about(cmd.help)
        .infer_long_args(true)
        .disable_help_flag(true)
        .disable_version_flag(true)
        .disable_help_subcommand(true)
        .allow_negative_numbers(true)
        .hide(cmd.hidden);
    if top {
        command = command.bin_name("qakit");
    }
    for opt in &cmd.opts {
        let mut arg = Arg::new(opt.id).help(opt.help);
        for long in &opt.longs {
            arg = arg.long(*long);
        }
        if let Some(short) = opt.short {
            arg = arg.short(short);
        }
        arg = match &opt.kind {
            Kind::True | Kind::False | Kind::Const(_) => arg.action(ArgAction::Count),
            Kind::Value(_) | Kind::Append => arg.action(ArgAction::Append).num_args(1),
            Kind::Optional(missing) => arg
                .action(ArgAction::Append)
                .num_args(0..=1)
                .default_missing_value(*missing),
        };
        if opt.required {
            arg = arg.required(true);
        }
        command = command.arg(arg);
    }
    if let Some(pos) = &cmd.pos {
        let arg = Arg::new(pos.dest).action(ArgAction::Append);
        let arg = match pos.nargs {
            Nargs::One => arg.num_args(1).required(true),
            Nargs::Optional => arg.num_args(0..=1),
            Nargs::Star => arg.num_args(0..),
            Nargs::Plus => arg.num_args(1..).required(true),
        };
        command = command.arg(arg);
    }
    for (index, (ids, required)) in cmd.groups.iter().enumerate() {
        command = command.group(
            ArgGroup::new(&*Box::leak(format!("group{index}").into_boxed_str()))
                .args(ids.iter().copied())
                .multiple(false)
                .required(*required),
        );
    }
    if !cmd.subs.is_empty() {
        command = command.subcommand_required(true);
        for sub in &cmd.subs {
            command = command.subcommand(to_clap(sub, false));
        }
    }
    command
}

// ─────────────────────────────── 결과 모양 ───────────────────────────────

/// clap 결과를 argparse Namespace와 같은 키 · 값으로 바꿔요.
/// 하위 명령의 값은 argparse처럼 위 명령 값 위에 덮어써요. 같은 dest를 쓰는 옵션(`--slim` · `--no-slim`)은 마지막 것이 이겨요.
fn namespace(cmd: &Cmd, matches: &ArgMatches) -> Result<Map<String, Value>, Reject> {
    let mut level = Map::new();
    for opt in &cmd.opts {
        if let Default::Value(value) = &opt.default {
            level
                .entry(opt.dest.to_string())
                .or_insert_with(|| value.clone());
        }
    }
    if let Some(func) = cmd.func {
        level.insert("func".into(), json!(func));
    }

    let mut chosen: Vec<(usize, &str, Value)> = Vec::new();
    for opt in &cmd.opts {
        if matches.value_source(opt.id) != Some(ValueSource::CommandLine) {
            continue;
        }
        let Some(last_index) = matches.indices_of(opt.id).and_then(|i| i.max()) else {
            continue;
        };
        let value = match &opt.kind {
            Kind::True => json!(true),
            Kind::False => json!(false),
            Kind::Const(value) => json!(value),
            Kind::Value(ty) => {
                let text = matches
                    .get_many::<String>(opt.id)
                    .and_then(|mut v| v.next_back())
                    .cloned()
                    .unwrap_or_default();
                convert(*ty, &text)
                    .ok_or_else(|| Reject::Error(format!("--{}: invalid value", opt.id)))?
            }
            Kind::Append => json!(matches
                .get_many::<String>(opt.id)
                .map(|v| v.cloned().collect::<Vec<String>>())
                .unwrap_or_default()),
            Kind::Optional(_) => json!(matches
                .get_many::<String>(opt.id)
                .and_then(|mut v| v.next_back())
                .cloned()),
        };
        chosen.push((last_index, opt.dest, value));
    }
    chosen.sort_by_key(|(index, _, _)| *index);
    for (_, dest, value) in chosen {
        level.insert(dest.to_string(), value);
    }

    if let Some(pos) = &cmd.pos {
        let values: Vec<String> = matches
            .get_many::<String>(pos.dest)
            .map(|v| v.cloned().collect())
            .unwrap_or_default();
        let value = match pos.nargs {
            Nargs::One => json!(values.first()),
            Nargs::Optional => values
                .first()
                .map(|v| json!(v))
                .unwrap_or_else(|| pos.default.clone()),
            Nargs::Star | Nargs::Plus => json!(values),
        };
        level.insert(pos.dest.to_string(), value);
    }

    if let (Some(dest), Some((name, sub_matches))) = (cmd.sub_dest, matches.subcommand()) {
        let sub = cmd
            .sub(name)
            .ok_or_else(|| Reject::Error(format!("invalid choice: {name}")))?;
        level.insert(dest.to_string(), json!(name));
        for (key, value) in namespace(sub, sub_matches)? {
            level.insert(key, value);
        }
    }
    Ok(level)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn version_after_unknown_option_wins() {
        assert!(matches!(
            parse(&spec::qakit(), &args(&["--bogus", "--version"])),
            Ok(Parsed::Version)
        ));
        assert!(matches!(
            parse(&spec::qakit(), &args(&["--build", "beta", "--version"])),
            Err(Reject::Error(_))
        ));
        assert!(matches!(
            parse(&spec::qakit(), &args(&["--version", "--s"])),
            Err(Reject::Error(_))
        ));
    }

    #[test]
    fn split_positionals_are_rejected() {
        let tree = spec::qakit();
        assert!(matches!(
            parse(&tree, &args(&["run", "a", "--reset", "b"])),
            Err(Reject::Error(_))
        ));
        assert!(matches!(
            parse(&tree, &args(&["run", "a", "b", "--reset"])),
            Ok(Parsed::Namespace(_))
        ));
    }

    #[test]
    fn python_number_rules() {
        assert_eq!(convert(Ty::Int, " 1_000 "), Some(json!(1000)));
        assert_eq!(convert(Ty::Int, "1__0"), None);
        assert_eq!(convert(Ty::Float, "2"), Some(json!(2.0)));
        assert_eq!(convert(Ty::Float, ".5"), Some(json!(0.5)));
        assert_eq!(convert(Ty::Float, "inf"), None);
    }
}
