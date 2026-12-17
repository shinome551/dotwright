//! 操作列の定義(issue #20)。名前とパラメータを付けた操作列を持ち、配置のたびに値を当てはめて描く。
//! ここでは保存形式と、値の当てはめ(式の計算)だけを扱う。描画は paint-ops の `definition`。
//!
//! 文字列の中の `{式}` を計算結果に置き換える(`{{` と `}}` は波括弧そのもの)。文字列全体が1つの
//! `{式}` なら、数値・真偽値はその型の JSON 値になる。式には数値・パラメータ・四則と `%`・比較・
//! `&&` `||` `!`・括弧・関数(floor ceil round abs min max)が使える。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{PaintError, Result};
use crate::project::Project;

/// 式1つの長さの上限(括弧の入れ子の深さも抑える)。
const MAX_EXPR_LEN: usize = 200;
const FUNCTIONS: [&str; 6] = ["floor", "ceil", "round", "abs", "min", "max"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Definition {
    /// 描く範囲の大きさ。数値か `"{式}"`
    pub width: Value,
    pub height: Value,
    /// パラメータ名と既定値(数値・文字列・真偽値)
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
    pub operations: Vec<DefinedOp>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DefinedOp {
    /// この式が真のときだけ実行する(波括弧は付けない)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub command: String,
    #[serde(default)]
    pub args: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
enum Val {
    Num(f64),
    Str(String),
    Bool(bool),
}

impl Val {
    fn from_json(v: &Value) -> Option<Val> {
        match v {
            Value::Number(n) => n.as_f64().map(Val::Num),
            Value::String(s) => Some(Val::Str(s.clone())),
            Value::Bool(b) => Some(Val::Bool(*b)),
            _ => None,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Val::Num(_) => "number",
            Val::Str(_) => "string",
            Val::Bool(_) => "boolean",
        }
    }

    fn into_json(self) -> Value {
        match self {
            // 整数を受け取る引数にも渡せるよう、端数がなければ整数にする
            Val::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => Value::from(n as i64),
            Val::Num(n) => Value::from(n),
            Val::Str(s) => Value::from(s),
            Val::Bool(b) => Value::from(b),
        }
    }

    fn into_text(self) -> String {
        match self.into_json() {
            Value::String(s) => s,
            v => v.to_string(),
        }
    }
}

/// パラメータの値の組。
#[derive(Debug, Clone)]
pub struct Scope {
    vars: BTreeMap<String, Val>,
    /// 定義時の検査中か(既定値では 0 除算などになっても、構文と型だけを見る)
    checking: bool,
}

impl Scope {
    /// 既定値に `given` を重ねる。未知の名前と、既定値と型の違う値はエラー。
    pub fn new(def: &Definition, given: &Map<String, Value>) -> Result<Scope> {
        let mut vars = BTreeMap::new();
        for (name, value) in &def.params {
            let value = Val::from_json(value).ok_or_else(|| {
                PaintError::invalid_argument(format!(
                    "default of parameter '{name}' must be a number, string or boolean"
                ))
            })?;
            vars.insert(name.clone(), value);
        }
        for (name, value) in given {
            let Some(default) = vars.get_mut(name) else {
                let known: Vec<_> = def.params.keys().map(String::as_str).collect();
                return Err(PaintError::invalid_argument(format!(
                    "unknown parameter '{name}' (defined: {})",
                    known.join(", ")
                )));
            };
            match Val::from_json(value) {
                Some(v) if v.kind() == default.kind() => *default = v,
                _ => {
                    return Err(PaintError::invalid_argument(format!(
                        "parameter '{name}' must be a {}, got {value}",
                        default.kind()
                    )))
                }
            }
        }
        Ok(Scope {
            vars,
            checking: false,
        })
    }

    /// 操作の引数に値を当てはめる。
    pub fn args(&self, args: &Map<String, Value>) -> Result<Map<String, Value>> {
        args.iter()
            .map(|(k, v)| {
                let v = match v {
                    // 文字として描く内容は、数値の式でも文字列のまま渡す
                    Value::String(s) if k == "text" => Value::String(self.text(s)?),
                    v => self.value(v)?,
                };
                Ok((k.clone(), v))
            })
            .collect()
    }

    pub fn condition(&self, when: &Option<String>) -> Result<bool> {
        match when {
            None => Ok(true),
            Some(src) => match self.eval(src)? {
                Val::Bool(b) => Ok(b),
                v => Err(PaintError::invalid_argument(format!(
                    "'when' must be a condition like \"n > 0\", but '{src}' is a {}",
                    v.kind()
                ))),
            },
        }
    }

    /// 描く範囲の幅・高さ。
    pub fn size(&self, v: &Value, what: &str) -> Result<u32> {
        let is_expr = v.is_string();
        let v = self.value(v)?;
        match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
            Some(n) if n > 0 => Ok(n),
            _ if self.checking && is_expr && v.is_number() => Ok(1),
            _ => Err(PaintError::invalid_argument(format!(
                "{what} must be a positive integer, got {v} (use floor / round for fractions)"
            ))),
        }
    }

    fn value(&self, v: &Value) -> Result<Value> {
        Ok(match v {
            Value::String(s) => {
                let pieces = split(s)?;
                match &pieces[..] {
                    [Piece::Expr(src)] => self.eval(src)?.into_json(),
                    _ => Value::String(self.text(s)?),
                }
            }
            Value::Array(items) => {
                Value::Array(items.iter().map(|v| self.value(v)).collect::<Result<_>>()?)
            }
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| Ok((k.clone(), self.value(v)?)))
                    .collect::<Result<_>>()?,
            ),
            v => v.clone(),
        })
    }

    fn text(&self, s: &str) -> Result<String> {
        split(s)?
            .into_iter()
            .map(|p| match p {
                Piece::Text(t) => Ok(t),
                Piece::Expr(src) => Ok(self.eval(src)?.into_text()),
            })
            .collect()
    }

    fn eval(&self, src: &str) -> Result<Val> {
        let fail = |reason: String| {
            PaintError::invalid_argument(format!("invalid expression '{src}': {reason}"))
        };
        if src.len() > MAX_EXPR_LEN {
            return Err(fail(format!("longer than {MAX_EXPR_LEN} bytes")));
        }
        let mut parser = Parser {
            tokens: tokenize(src).map_err(fail)?,
            at: 0,
            scope: self,
        };
        let v = parser.binary(0).map_err(fail)?;
        match parser.tokens.get(parser.at) {
            Some(t) => Err(fail(format!("unexpected '{}'", t.text()))),
            None => Ok(v),
        }
    }
}

enum Piece<'a> {
    Text(String),
    Expr(&'a str),
}

/// 文字列を、そのままの部分と `{式}` に分ける。
fn split(s: &str) -> Result<Vec<Piece<'_>>> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(['{', '}']) {
        text.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            text.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        let end = tail.find('}').filter(|&end| end > 0).ok_or_else(|| {
            PaintError::invalid_argument(format!(
                "unmatched brace in '{s}' (write {{{{ or }}}} for a literal brace)"
            ))
        })?;
        if !text.is_empty() {
            pieces.push(Piece::Text(std::mem::take(&mut text)));
        }
        pieces.push(Piece::Expr(&tail[1..end]));
        rest = &tail[end + 1..];
    }
    text.push_str(rest);
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    Ok(pieces)
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    Name(String),
    Op(&'static str),
}

impl Token {
    fn text(&self) -> String {
        match self {
            Token::Num(n) => n.to_string(),
            Token::Name(s) => s.clone(),
            Token::Op(s) => s.to_string(),
        }
    }
}

/// 2文字の記号を先に調べる。
const OPERATORS: [&str; 18] = [
    "<=", ">=", "==", "!=", "&&", "||", "<", ">", "!", "+", "-", "*", "/", "%", "(", ")", ",", "=",
];

/// 弱く結び付く順の二項演算子。
const LEVELS: [&[&str]; 5] = [
    &["||"],
    &["&&"],
    &["<=", ">=", "==", "!=", "<", ">"],
    &["+", "-"],
    &["*", "/", "%"],
];

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn tokenize(src: &str) -> std::result::Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut rest = src.trim_start();
    while let Some(c) = rest.chars().next() {
        let len = if c.is_ascii_digit() || c == '.' {
            let len = rest
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(rest.len());
            let n = rest[..len].parse();
            tokens.push(Token::Num(
                n.map_err(|_| format!("bad number '{}'", &rest[..len]))?,
            ));
            len
        } else if is_name_char(c) {
            let len = rest.find(|c| !is_name_char(c)).unwrap_or(rest.len());
            tokens.push(Token::Name(rest[..len].to_string()));
            len
        } else {
            let op = OPERATORS.iter().find(|op| rest.starts_with(**op));
            let op = op.ok_or_else(|| format!("unexpected '{c}'"))?;
            tokens.push(Token::Op(op));
            op.len()
        };
        rest = rest[len..].trim_start();
    }
    Ok(tokens)
}

/// 構文を読みながら計算する。
struct Parser<'a> {
    tokens: Vec<Token>,
    at: usize,
    scope: &'a Scope,
}

impl Parser<'_> {
    fn take(&mut self, ops: &[&'static str]) -> Option<&'static str> {
        match self.tokens.get(self.at) {
            Some(Token::Op(op)) if ops.contains(op) => {
                self.at += 1;
                Some(op)
            }
            _ => None,
        }
    }

    fn expect(&mut self, op: &'static str) -> std::result::Result<(), String> {
        self.take(&[op])
            .map(|_| ())
            .ok_or_else(|| format!("expected '{op}'"))
    }

    fn binary(&mut self, level: usize) -> std::result::Result<Val, String> {
        let Some(ops) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        while let Some(op) = self.take(ops) {
            let right = self.binary(level + 1)?;
            left = self.apply(op, left, right)?;
        }
        Ok(left)
    }

    fn apply(&self, op: &str, a: Val, b: Val) -> std::result::Result<Val, String> {
        let kinds = format!("{} {op} {}", a.kind(), b.kind());
        Ok(match (op, a, b) {
            ("==", a, b) if a.kind() == b.kind() => Val::Bool(a == b),
            ("!=", a, b) if a.kind() == b.kind() => Val::Bool(a != b),
            ("&&", Val::Bool(a), Val::Bool(b)) => Val::Bool(a && b),
            ("||", Val::Bool(a), Val::Bool(b)) => Val::Bool(a || b),
            (_, Val::Num(a), Val::Num(b)) => match op {
                "<" => Val::Bool(a < b),
                ">" => Val::Bool(a > b),
                "<=" => Val::Bool(a <= b),
                ">=" => Val::Bool(a >= b),
                "+" => self.number(a + b)?,
                "-" => self.number(a - b)?,
                "*" => self.number(a * b)?,
                "/" => self.number(a / b)?,
                // 負の数でも 0 以上の余りにする(市松や周期の計算が途切れない)
                "%" => self.number(a.rem_euclid(b))?,
                _ => return Err(format!("cannot compute {kinds}")),
            },
            _ => return Err(format!("cannot compute {kinds}")),
        })
    }

    fn number(&self, n: f64) -> std::result::Result<Val, String> {
        match n.is_finite() {
            true => Ok(Val::Num(n)),
            false if self.scope.checking => Ok(Val::Num(1.0)),
            false => Err("division by zero or overflow".into()),
        }
    }

    fn unary(&mut self) -> std::result::Result<Val, String> {
        match self.take(&["-", "!"]) {
            Some(op) => match (op, self.unary()?) {
                ("-", Val::Num(n)) => Ok(Val::Num(-n)),
                ("!", Val::Bool(b)) => Ok(Val::Bool(!b)),
                (_, v) => Err(format!("cannot compute {op}{}", v.kind())),
            },
            None => self.primary(),
        }
    }

    fn primary(&mut self) -> std::result::Result<Val, String> {
        if self.take(&["("]).is_some() {
            let v = self.binary(0)?;
            self.expect(")")?;
            return Ok(v);
        }
        let token = self
            .tokens
            .get(self.at)
            .cloned()
            .ok_or("it is incomplete")?;
        self.at += 1;
        match token {
            Token::Num(n) => Ok(Val::Num(n)),
            Token::Op(op) => Err(format!("unexpected '{op}'")),
            Token::Name(name) if FUNCTIONS.contains(&name.as_str()) => self.call(&name),
            Token::Name(name) => self
                .scope
                .vars
                .get(&name)
                .cloned()
                .ok_or_else(|| format!("unknown parameter '{name}'")),
        }
    }

    fn call(&mut self, name: &str) -> std::result::Result<Val, String> {
        self.expect("(")?;
        let mut args = Vec::new();
        loop {
            match self.binary(0)? {
                Val::Num(n) => args.push(n),
                v => return Err(format!("{name}() takes numbers, got a {}", v.kind())),
            }
            if self.take(&[","]).is_none() {
                break;
            }
        }
        self.expect(")")?;
        let n = match (name, &args[..]) {
            ("floor", [a]) => a.floor(),
            ("ceil", [a]) => a.ceil(),
            ("round", [a]) => a.round(),
            ("abs", [a]) => a.abs(),
            ("min", [_, _, ..]) => args.iter().copied().fold(f64::INFINITY, f64::min),
            ("max", [_, _, ..]) => args.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            _ => return Err(format!("wrong number of arguments for {name}()")),
        };
        Ok(Val::Num(n))
    }
}

impl Definition {
    /// 名前・式の構文・式の中のパラメータ名と型を検査する。
    pub fn validate(&self, name: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Err(PaintError::invalid_argument(
                "definition name must not be empty",
            ));
        }
        for param in self.params.keys() {
            let starts_ok = param.starts_with(|c| is_name_char(c) && !c.is_ascii_digit());
            if !starts_ok || !param.chars().all(is_name_char) || FUNCTIONS.contains(&&param[..]) {
                return Err(PaintError::invalid_argument(format!(
                    "invalid parameter name '{param}' (use letters, digits and '_')"
                )));
            }
        }
        if self.operations.is_empty() {
            return Err(PaintError::invalid_argument("definition has no operations"));
        }
        let scope = Scope {
            checking: true,
            ..Scope::new(self, &Map::new())?
        };
        scope.size(&self.width, "width")?;
        scope.size(&self.height, "height")?;
        for (index, op) in self.operations.iter().enumerate() {
            scope
                .condition(&op.when)
                .and_then(|_| scope.args(&op.args))
                .map_err(|source| op.failed(name, index, source))?;
        }
        Ok(())
    }
}

impl DefinedOp {
    /// どの定義の何番目の操作で失敗したかを付ける(入れ子では最も内側だけ)。
    pub fn failed(&self, name: &str, index: usize, source: PaintError) -> PaintError {
        match source {
            e @ PaintError::BatchFailed { .. } => e,
            e => PaintError::BatchFailed {
                index,
                command: format!("{} in definition '{name}'", self.command),
                source: Box::new(e),
            },
        }
    }
}

impl Project {
    pub fn definition(&self, name: &str) -> Result<&Definition> {
        self.definitions.get(name).ok_or_else(|| unknown(name))
    }
}

pub fn unknown(name: &str) -> PaintError {
    PaintError::invalid_argument(format!(
        "unknown definition '{name}' (register it with 'define' first)"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scope() -> Scope {
        let def = Definition {
            width: json!(1),
            height: json!(1),
            params: BTreeMap::from([
                ("s".into(), json!(12)),
                ("n".into(), json!(-3)),
                ("色".into(), json!("red")),
                ("on".into(), json!(true)),
            ]),
            operations: vec![],
        };
        Scope::new(&def, &Map::new()).unwrap()
    }

    #[test]
    fn expressions_follow_usual_precedence_and_keep_types() {
        for (src, want) in [
            ("{s}", json!(12)),
            ("{1 + 2 * 3}", json!(7)),
            ("{(1 + 2) * 3}", json!(9)),
            ("{10 - 4 - 3}", json!(3)),
            ("{-s / 8}", json!(-1.5)),
            ("{n % 4}", json!(1)),
            ("{floor(s / 5) + max(1, n, 2)}", json!(4)),
            ("{s > 10 && !(n == 0) || 1 / 2 > 3}", json!(true)),
            ("{色}", json!("red")),
            ("{色 == 色}", json!(true)),
            ("0,{s} {s/2},{n}", json!("0,12 6,-3")),
            ("{{{s}}}", json!("{12}")),
            ("plain", json!("plain")),
        ] {
            assert_eq!(scope().value(&json!(src)).unwrap(), want, "{src}");
        }
        // 文字を描く引数だけは数値にしない
        let args = json!({ "text": "{s}", "x": ["{s}", { "y": "{on}" }] });
        let got = scope().args(args.as_object().unwrap()).unwrap();
        assert_eq!(
            Value::Object(got),
            json!({ "text": "12", "x": [12, { "y": true }] })
        );
    }

    #[test]
    fn broken_expressions_are_errors() {
        for src in [
            "{",
            "}",
            "{s",
            "{}",
            "{s s}",
            "{1 +}",
            "{(1}",
            "{t}",
            "{1/0}",
            "{s + 色}",
            "{s = 1}",
            "{floor()}",
            "{min(1)}",
            "{1.2.3}",
            "{s && on}",
            "{色 < 色}",
            "{!s}",
            "{s; 1}",
        ] {
            assert!(scope().value(&json!(src)).is_err(), "{src}");
        }
        let long = format!("{{{}1}}", "(".repeat(5000));
        assert!(scope().value(&json!(long)).is_err());
    }
}
