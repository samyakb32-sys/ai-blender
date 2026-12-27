//! Colours as people write them: `"#d05a28"` wherever a request takes linear RGB, and an opacity of 1
//! where it is not asked for or not given.

use serde_json::{json, Value};

/// Whether a field of this name holds a colour, or several.
fn named(key: &str) -> bool {
    key.ends_with("color")
        || key.ends_with("colors")
        || matches!(key, "emissive" | "sheen" | "background")
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa` as linear RGB, with the opacity if it has one.
fn read(text: &str) -> Option<Vec<f64>> {
    let hex = text.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok();
    let bytes: Vec<u8> = match hex.len() {
        3 => (0..3).filter_map(digit).map(|v| v * 17).collect(),
        6 | 8 => (0..hex.len() / 2)
            .filter_map(|i| Some(digit(2 * i)? * 16 + digit(2 * i + 1)?))
            .collect(),
        _ => return None,
    };
    let linear = |(i, b): (usize, &u8)| {
        let s = f64::from(*b) / 255.0;
        let v = match s {
            s if i == 3 => s,
            s if s <= 0.04045 => s / 12.92,
            s => ((s + 0.055) / 1.055).powf(2.4),
        };
        (v * 1e6).round() / 1e6
    };
    Some(bytes.iter().enumerate().map(linear).collect())
}

/// Everything below a field that holds colours.
fn translate(v: &mut Value) {
    match v {
        Value::String(s) => {
            if let Some(c) = read(s) {
                *v = json!(c);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(translate),
        Value::Object(map) => map.values_mut().for_each(translate),
        _ => {}
    }
}

/// Three numbers for four and the other way round, if nothing is lost.
fn fit(v: &mut Value, want: usize) {
    if let Value::Array(n) = v {
        if n.len() == 4 && want == 3 && n[3].as_f64() == Some(1.0) {
            n.pop();
        } else if n.len() == 3 && want == 4 && n.iter().all(Value::is_number) {
            n.push(json!(1.0));
        }
    }
}

/// Translates the colours of one op or output.
pub(crate) fn understand(item: &mut Value) {
    let four = matches!(
        item["op"].as_str(),
        Some("material.create" | "material.update")
    );
    walk(item, four);
}

fn walk(v: &mut Value, four: bool) {
    match v {
        Value::Array(items) => items.iter_mut().for_each(|v| walk(v, four)),
        Value::Object(map) => {
            for (key, v) in map {
                if named(key) {
                    translate(v);
                    if !key.ends_with('s') {
                        fit(v, if four && key == "base_color" { 4 } else { 3 });
                    }
                }
                walk(v, four);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_colours_and_opacities() {
        let mut v = json!({"op":"material.create","id":"#fff","base_color":"#ff8000","emissive":"#000",
            "sheen":[1,1,1,1]});
        understand(&mut v);
        assert_eq!(v["id"], "#fff");
        assert_eq!(v["base_color"], json!([1.0, 0.215861, 0.0, 1.0]));
        assert_eq!(v["emissive"], json!([0.0, 0.0, 0.0]));
        assert_eq!(v["sheen"], json!([1, 1, 1]));

        let mut v = json!({"op":"value.animate","id":"m","keys":{"base_color":[[0,"#ffffff"],[9,[1,0,0]]]}});
        understand(&mut v);
        assert_eq!(
            v["keys"]["base_color"],
            json!([[0, [1.0, 1.0, 1.0]], [9, [1, 0, 0]]])
        );

        // What would lose something, or is a formula or no colour, stays for others to judge.
        let mut v = json!({"color":"#ff000080","base_color":"mix(#ff0000, #00ff00, 0.5)","top_color":"#12",
            "background":[1,1,1,0.5],"colors":["#ffffff",[0,0,0]]});
        understand(&mut v);
        assert_eq!(v["color"].as_array().map(Vec::len), Some(4));
        assert_eq!(v["base_color"], "mix(#ff0000, #00ff00, 0.5)");
        assert_eq!(v["top_color"], "#12");
        assert_eq!(v["background"], json!([1, 1, 1, 0.5]));
        assert_eq!(v["colors"], json!([[1.0, 1.0, 1.0], [0, 0, 0]]));
    }
}
