//! ランドマーク(名前付きの点)と比率の計測(issue #28)。
//!
//! 点は絵の側(`Project::landmarks`、キャンバス座標)と参照ガイドの側(`Guide::landmarks`、元画像の画素座標)に
//! 別々に持ち、同じ名前どうしを比べる。ガイド側は画像に結び付くので、ガイドの位置・倍率を変えると追随する。
//! 座標は整数がピクセルの中心。名前付きregionと同じく undo 履歴・checkpoint・export の対象外。

use serde::{Deserialize, Serialize};

use crate::error::{PaintError, Result};
use crate::project::Project;

pub type Point = (f64, f64);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Landmark {
    pub name: String,
    pub x: f64,
    pub y: f64,
}

/// 点を置く側。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Canvas,
    Guide,
}

/// 名前で使えない文字(計測の式の区切りと紛れるもの)。
const RESERVED: &[char] = &[':', '/', '=', ','];

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains(|c: char| c.is_whitespace() || RESERVED.contains(&c)) {
        return Err(PaintError::invalid_argument(format!(
            "invalid landmark name '{name}' (must not be empty or contain spaces or any of ':/=,')"
        )));
    }
    Ok(())
}

/// 画像(width×height)の画素の範囲にあるか。座標は画素の中心なので、端は ±0.5 まで。
fn check_inside((x, y): Point, width: u32, height: u32, what: &str) -> Result<()> {
    let inside = |v: f64, size: u32| (-0.5..=size as f64 - 0.5).contains(&v);
    if inside(x, width) && inside(y, height) {
        return Ok(());
    }
    Err(PaintError::invalid_argument(format!(
        "landmark ({x}, {y}) is outside the {what} ({width}x{height})"
    )))
}

pub(crate) fn validate(landmarks: &[Landmark]) -> Result<()> {
    for (i, l) in landmarks.iter().enumerate() {
        let duplicate = landmarks[..i].iter().any(|o| o.name == l.name);
        if check_name(&l.name).is_err() || duplicate || !l.x.is_finite() || !l.y.is_finite() {
            return Err(PaintError::invalid_format(format!(
                "invalid landmark '{}'",
                l.name
            )));
        }
    }
    Ok(())
}

/// 両側を合わせた1点。座標はどちらもキャンバス座標。
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub name: String,
    pub canvas: Option<Point>,
    pub guide: Option<Point>,
    /// ガイド側の元画像での座標
    pub source: Option<Point>,
}

impl Project {
    /// 登録する(同名は上書き)。ガイド側の座標は `source` が真なら元画像の画素、偽ならキャンバス座標。
    pub fn landmark_add(&mut self, side: Side, name: &str, at: Point, source: bool) -> Result<()> {
        check_name(name)?;
        let (width, height) = (self.width, self.height);
        let (list, (x, y)) = match side {
            Side::Canvas => {
                if source {
                    return Err(PaintError::invalid_argument(
                        "source coordinates are only available for landmarks on the guide",
                    ));
                }
                check_inside(at, width, height, "canvas")?;
                (&mut self.landmarks, at)
            }
            Side::Guide => {
                let guide = self.guide_mut()?;
                let at = if source { at } else { guide.to_source(at) };
                check_inside(at, guide.source_width, guide.source_height, "guide image")?;
                (&mut guide.landmarks, at)
            }
        };
        let landmark = Landmark {
            name: name.to_string(),
            x,
            y,
        };
        match list.iter_mut().find(|l| l.name == name) {
            Some(l) => *l = landmark,
            None => list.push(landmark),
        }
        Ok(())
    }

    /// 削除する。`side` の省略時は両側。どこにも無ければエラー。
    pub fn landmark_remove(&mut self, side: Option<Side>, name: &str) -> Result<()> {
        let mut removed = false;
        let mut drop_from = |list: &mut Vec<Landmark>| {
            let before = list.len();
            list.retain(|l| l.name != name);
            removed |= list.len() != before;
        };
        if side != Some(Side::Guide) {
            drop_from(&mut self.landmarks);
        }
        if side != Some(Side::Canvas) {
            if let Some(guide) = &mut self.guide {
                drop_from(&mut guide.landmarks);
            }
        }
        if removed {
            Ok(())
        } else {
            Err(self.unknown_landmark(name))
        }
    }

    /// 両側の点を名前で組にした一覧(絵の側の登録順、続けてガイドだけの点)。
    pub fn landmark_pairs(&self) -> Vec<Pair> {
        let mut pairs: Vec<Pair> = self
            .landmarks
            .iter()
            .map(|l| Pair {
                name: l.name.clone(),
                canvas: Some((l.x, l.y)),
                guide: None,
                source: None,
            })
            .collect();
        for (guide, l) in self
            .guide
            .iter()
            .flat_map(|g| g.landmarks.iter().map(move |l| (g, l)))
        {
            let source = Some((l.x, l.y));
            let at = Some(guide.to_canvas((l.x, l.y)));
            match pairs.iter_mut().find(|p| p.name == l.name) {
                Some(p) => (p.guide, p.source) = (at, source),
                None => pairs.push(Pair {
                    name: l.name.clone(),
                    canvas: None,
                    guide: at,
                    source,
                }),
            }
        }
        pairs
    }

    /// 指定した名前の点。どちらの側にも無ければエラー。
    pub fn landmark_pair(&self, name: &str) -> Result<Pair> {
        self.landmark_pairs()
            .into_iter()
            .find(|p| p.name == name)
            .ok_or_else(|| self.unknown_landmark(name))
    }

    fn unknown_landmark(&self, name: &str) -> PaintError {
        let names: Vec<String> = self.landmark_pairs().into_iter().map(|p| p.name).collect();
        PaintError::invalid_argument(format!(
            "unknown landmark '{name}' (registered: {})",
            if names.is_empty() {
                "none".to_string()
            } else {
                names.join(", ")
            }
        ))
    }
}

/// 距離の向き。`X` / `Y` は符号付き(2点目 - 1点目)、`Straight` は直線距離。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Along {
    X,
    Y,
    Straight,
}

/// 2点の間の距離の指定。`a:b` / `x:a:b` / `y:a:b`。
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub along: Along,
    pub from: String,
    pub to: String,
}

impl Span {
    pub fn parse(spec: &str) -> Result<Span> {
        let parts: Vec<&str> = spec.split(':').map(str::trim).collect();
        let (along, from, to) = match parts[..] {
            [from, to] => (Along::Straight, from, to),
            ["x", from, to] => (Along::X, from, to),
            ["y", from, to] => (Along::Y, from, to),
            _ => {
                return Err(PaintError::invalid_argument(format!(
                    "invalid pair '{spec}' (expected 'a:b', 'x:a:b' or 'y:a:b')"
                )))
            }
        };
        Ok(Span {
            along,
            from: from.to_string(),
            to: to.to_string(),
        })
    }

    pub fn length(&self, (ax, ay): Point, (bx, by): Point) -> f64 {
        match self.along {
            Along::X => bx - ax,
            Along::Y => by - ay,
            Along::Straight => (bx - ax).hypot(by - ay),
        }
    }
}

/// 比率の指定。`[名前=]分子/分母`。
#[derive(Debug, Clone, PartialEq)]
pub struct Ratio {
    pub name: Option<String>,
    pub numerator: Span,
    pub denominator: Span,
}

impl Ratio {
    pub fn parse(spec: &str) -> Result<Ratio> {
        let (name, body) = match spec.split_once('=') {
            Some((name, body)) => (Some(name.trim().to_string()), body),
            None => (None, spec),
        };
        let (numerator, denominator) = body.split_once('/').ok_or_else(|| {
            PaintError::invalid_argument(format!(
                "invalid ratio '{spec}' (expected '[name=]pair/pair', e.g. \"eye=y:top:eye/y:top:chin\")"
            ))
        })?;
        Ok(Ratio {
            name,
            numerator: Span::parse(numerator)?,
            denominator: Span::parse(denominator)?,
        })
    }
}
