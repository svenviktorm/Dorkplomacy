//! Power colours and picking a readable text colour on top of them.

/// Used for powers whose variant entry has no colour.
const PALETTE: &[&str] = &[
    "#e6194b", "#3cb44b", "#4363d8", "#f58231", "#911eb4", "#42d4f4", "#f032e6", "#bfef45", "#fabed4", "#469990",
    "#dcbeff", "#9a6324", "#fffac8", "#800000", "#aaffc3", "#808000",
];

/// `color` mixed with white (`white` = 0: unchanged, 1: white), as #rrggbb.
pub fn tint(color: &str, white: f64) -> Option<String> {
    let (r, g, b) = parse(color)?;
    let mix = |c: f64| ((c + (1.0 - c) * white) * 255.0).round().clamp(0.0, 255.0) as u8;
    Some(format!("#{:02x}{:02x}{:02x}", mix(r), mix(g), mix(b)))
}

pub fn fallback(index: usize) -> &'static str {
    PALETTE[index % PALETTE.len()]
}

/// Black or white, whichever reads better on `background`. Understands
/// `#rgb`, `#rrggbb`, `rgb(...)` and `hsl(...)`; anything else gets black.
pub fn text_on(background: &str) -> &'static str {
    match parse(background) {
        Some((r, g, b)) if 0.299 * r + 0.587 * g + 0.114 * b < 0.55 => "#fff",
        _ => "#000",
    }
}

/// Red, green and blue between 0 and 1.
fn parse(color: &str) -> Option<(f64, f64, f64)> {
    let c = color.trim().to_ascii_lowercase();
    if let Some(hex) = c.strip_prefix('#') {
        let digit = |i: usize, n: usize| u8::from_str_radix(hex.get(i..i + n)?, 16).ok();
        return match hex.len() {
            3 => {
                let v = |i| digit(i, 1).map(|d| f64::from(d * 17) / 255.0);
                Some((v(0)?, v(1)?, v(2)?))
            }
            6 => {
                let v = |i| digit(i, 2).map(|d| f64::from(d) / 255.0);
                Some((v(0)?, v(2)?, v(4)?))
            }
            _ => None,
        };
    }
    let (func, args) = c.split_once('(')?;
    let nums: Vec<f64> = args
        .trim_end_matches(')')
        .split(|ch: char| ch == ',' || ch == '/' || ch.is_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.trim_end_matches(['%', 'g', 'd', 'e']).parse().ok())
        .collect();
    match (func.trim(), nums.as_slice()) {
        ("rgb" | "rgba", [r, g, b, ..]) => Some((r / 255.0, g / 255.0, b / 255.0)),
        ("hsl" | "hsla", [h, s, l, ..]) => Some(hsl_to_rgb(*h, s / 100.0, l / 100.0)),
        _ => None,
    }
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let a = s * l.min(1.0 - l);
    let f = |n: f64| {
        let k = (n + h / 30.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    (f(0.0), f(8.0), f(4.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_text() {
        assert_eq!(text_on("#1c71d8"), "#fff");
        assert_eq!(text_on("#99c1f1"), "#000");
        assert_eq!(text_on("#fff"), "#000");
        assert_eq!(text_on("hsl(60 55% 55%)"), "#000");
        assert_eq!(text_on("hsl(240, 100%, 25%)"), "#fff");
        assert_eq!(text_on("rgb(0, 0, 0)"), "#fff");
        assert_eq!(text_on("tomato"), "#000");
    }

    #[test]
    fn tints() {
        assert_eq!(tint("#000000", 0.5).as_deref(), Some("#808080"));
        assert_eq!(tint("#1c71d8", 0.0).as_deref(), Some("#1c71d8"));
        assert_eq!(tint("#f00", 1.0).as_deref(), Some("#ffffff"));
        assert_eq!(tint("tomato", 0.5), None);
    }
}
