//! Settings forms: what the browser gets to draw one, and the check of what it sends back
//! against the fields the plugin described.

use std::collections::BTreeMap;

use serde_json::{Map, Value as Json, json};
use soul2web_api::{Field, Kind, Label, Settings, Value, Values};

/// Limits of texts and lists whose field names none.
const TEXT: u32 = 4096;
const MULTILINE: u32 = 65_536;
const LINES: usize = 1000;

/// The largest whole number a browser holds exactly.
const EXACT: u64 = (1 << 53) - 1;

/// The fields that are wrong and why.
pub type Errors = BTreeMap<String, Label>;

fn wrong(english: impl Into<String>, german: impl Into<String>) -> Label {
    Label::from(english.into()).de(german)
}

/// The form as the browser draws it, in the user's language.
pub fn to_json(settings: &Settings, lang: &str) -> Json {
    let sections = settings.sections.iter().map(|section| {
        json!({
            "title": section.title.get(lang),
            "description": section.description.get(lang),
            "fields": section.fields.iter().map(|f| field_json(f, lang)).collect::<Vec<_>>(),
        })
    });
    json!({ "sections": sections.collect::<Vec<_>>() })
}

fn value_json(value: Option<&Value>) -> Json {
    match value {
        Some(Value::Bool(v)) => json!(v),
        // As text, or the browser would round it.
        Some(Value::Int(v)) if v.unsigned_abs() > EXACT => json!(v.to_string()),
        Some(Value::Int(v)) => json!(v),
        Some(Value::Number(v)) => json!(v),
        Some(Value::Text(v)) => json!(v),
        Some(Value::List(v)) => json!(v),
        None => Json::Null,
    }
}

fn field_json(field: &Field, lang: &str) -> Json {
    let options = field
        .options
        .iter()
        .map(|(value, label)| json!({ "value": value, "label": label.get(lang) }));
    // Never the value of a secret, whatever a plugin sent; a kind of a newer crate may be one.
    let hidden = matches!(field.kind, Kind::Secret | Kind::Unknown);
    let value = field.value.as_ref().filter(|_| !hidden);
    json!({
        "key": field.key,
        "type": field.kind.name(),
        "label": field.label.get(lang),
        "help": field.help.get(lang),
        "value": value_json(value),
        "min": field.min,
        "max": field.max,
        "step": field.step,
        "options": options.collect::<Vec<_>>(),
        "max_length": field.max_length,
        "placeholder": field.placeholder,
        "restart": field.restart,
        "readonly": field.readonly || field.kind == Kind::Unknown,
        "required": field.required,
        "set": field.set,
    })
}

/// The changed values, or what is wrong with them. Unchanged fields and empty secrets are left
/// out.
pub fn check(settings: &Settings, input: &Map<String, Json>) -> Result<Values, Errors> {
    let mut values = Values::default();
    let mut errors = Errors::new();
    for (key, raw) in input {
        let Some(field) = settings.fields().find(|f| &f.key == key) else {
            errors.insert(
                key.clone(),
                wrong("Unknown setting.", "Unbekannte Einstellung."),
            );
            continue;
        };
        if field.readonly {
            continue;
        }
        match read(field, raw) {
            Ok(Some(value)) if field.value.as_ref() != Some(&value) => {
                values.0.insert(key.clone(), value);
            }
            Ok(_) => {}
            Err(why) => {
                errors.insert(key.clone(), why);
            }
        }
    }
    if errors.is_empty() {
        Ok(values)
    } else {
        Err(errors)
    }
}

fn read(field: &Field, raw: &Json) -> Result<Option<Value>, Label> {
    let required = || wrong("This is required.", "Das ist erforderlich.");
    let value = match field.kind {
        Kind::Toggle => Value::Bool(
            raw.as_bool()
                .ok_or_else(|| wrong("On or off.", "An oder aus."))?,
        ),
        Kind::Integer => Value::Int(integer(field, raw)?),
        Kind::Number => Value::Number(number(field, raw)?),
        Kind::Text | Kind::Multiline | Kind::Secret => {
            let multiline = field.kind == Kind::Multiline;
            let text = text(field, raw, multiline)?;
            if field.kind == Kind::Secret && text.is_empty() {
                return Ok(None);
            }
            if field.required && text.trim().is_empty() {
                return Err(required());
            }
            Value::Text(text)
        }
        Kind::List => {
            let lines = lines(field, raw)?;
            if field.required && lines.is_empty() {
                return Err(required());
            }
            Value::List(lines)
        }
        Kind::Choice => {
            let chosen = raw.as_str().unwrap_or_default();
            if !field.options.iter().any(|(value, _)| value == chosen) {
                return Err(wrong(
                    "Choose one of the values.",
                    "Bitte einen Wert wählen.",
                ));
            }
            Value::Text(chosen.to_owned())
        }
        Kind::Color => {
            let color = raw.as_str().unwrap_or_default();
            let hex = color
                .strip_prefix('#')
                .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
            if !hex {
                return Err(wrong("A colour like #3fa9f5.", "Eine Farbe wie #3fa9f5."));
            }
            Value::Text(color.to_ascii_lowercase())
        }
        Kind::Unknown => return Ok(None),
    };
    Ok(Some(value))
}

fn range_error(field: &Field) -> Label {
    match (field.min, field.max) {
        (Some(min), Some(max)) => wrong(
            format!("From {min} to {max}."),
            format!("Von {min} bis {max}."),
        ),
        (Some(min), None) => wrong(format!("At least {min}."), format!("Mindestens {min}.")),
        (None, Some(max)) => wrong(format!("At most {max}."), format!("Höchstens {max}.")),
        (None, None) => wrong("A number.", "Eine Zahl."),
    }
}

fn number(field: &Field, raw: &Json) -> Result<f64, Label> {
    let number = raw
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| wrong("A number.", "Eine Zahl."))?;
    in_range(field, number)
}

fn in_range(field: &Field, number: f64) -> Result<f64, Label> {
    let inside =
        field.min.is_none_or(|min| number >= min) && field.max.is_none_or(|max| number <= max);
    inside.then_some(number).ok_or_else(|| range_error(field))
}

/// A whole number; the browser sends one it cannot hold exactly as text.
fn integer(field: &Field, raw: &Json) -> Result<i64, Label> {
    let integer = raw
        .as_i64()
        .or_else(|| raw.as_str()?.parse().ok())
        .ok_or_else(|| wrong("A whole number.", "Eine ganze Zahl."))?;
    #[allow(clippy::cast_precision_loss)] // The limits of a field are no finer.
    in_range(field, integer as f64)?;
    Ok(integer)
}

fn too_long(most: u32) -> Label {
    wrong(
        format!("At most {most} characters."),
        format!("Höchstens {most} Zeichen."),
    )
}

fn text(field: &Field, raw: &Json, multiline: bool) -> Result<String, Label> {
    let text = raw.as_str().ok_or_else(|| wrong("A text.", "Ein Text."))?;
    let text = text.replace("\r\n", "\n");
    let most = field
        .max_length
        .unwrap_or(if multiline { MULTILINE } else { TEXT });
    if text.chars().count() > most as usize {
        return Err(too_long(most));
    }
    let allowed = |c: char| !c.is_control() || (multiline && matches!(c, '\n' | '\t'));
    if !text.chars().all(allowed) {
        return Err(wrong(
            "Contains characters that are not allowed.",
            "Enthält nicht erlaubte Zeichen.",
        ));
    }
    Ok(text)
}

fn lines(field: &Field, raw: &Json) -> Result<Vec<String>, Label> {
    let list = raw
        .as_array()
        .ok_or_else(|| wrong("A list.", "Eine Liste."))?;
    if list.len() > LINES {
        return Err(wrong(
            format!("At most {LINES} entries."),
            format!("Höchstens {LINES} Einträge."),
        ));
    }
    let mut out = Vec::with_capacity(list.len());
    for line in list {
        let line = text(field, line, false)?;
        if !line.trim().is_empty() {
            out.push(line);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Settings {
        Settings::new()
            .field(Field::integer("n", "N").range(1, 10).value(3))
            .field(Field::text("t", "T").max_length(3).required().value("a"))
            .field(Field::secret("s", "S").is_set(true))
            .field(Field::list("l", "L"))
            .field(Field::choice("c", "C").option("x", "X"))
            .field(Field::color("f", "F"))
            .field(Field::toggle("r", "R").readonly().value(true))
    }

    fn send(input: &Json) -> Result<Values, Errors> {
        check(&form(), input.as_object().unwrap())
    }

    #[test]
    fn only_changes_come_back() {
        let values = send(&json!({
            "n": 3, "t": "abc", "s": "", "l": ["a", " "], "c": "x", "f": "#AABBCC", "r": false
        }))
        .unwrap();
        assert_eq!(values.int("n"), None);
        assert_eq!(values.text("t"), Some("abc"));
        assert_eq!(values.get("s"), None);
        assert_eq!(values.list("l"), Some(&["a".to_owned()][..]));
        assert_eq!(values.text("c"), Some("x"));
        assert_eq!(values.text("f"), Some("#aabbcc"));
        assert_eq!(values.bool("r"), None);
        assert_eq!(send(&json!({"s": "key"})).unwrap().text("s"), Some("key"));
    }

    #[test]
    fn wrong_values_are_named() {
        let errors = send(&json!({
            "n": 11, "t": "abcd", "l": [1], "c": "y", "f": "red", "zz": 1
        }))
        .unwrap_err();
        assert_eq!(
            errors.keys().collect::<Vec<_>>(),
            ["c", "f", "l", "n", "t", "zz"]
        );
        assert_eq!(errors["n"].get("de"), "Von 1 bis 10.");
        for bad in [json!({"n": 2.5}), json!({"t": " "}), json!({"t": "a\nb"})] {
            assert!(send(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_value_of_an_unknown_kind_stays_on_the_server() {
        let mut field = Field::text("k", "K").value("hunter2");
        field.kind = Kind::Unknown;
        let form = to_json(&Settings::new().field(field), "en");
        assert!(!form.to_string().contains("hunter2"));
        assert_eq!(form["sections"][0]["fields"][0]["readonly"], true);
    }

    #[test]
    fn large_numbers_stay_exact() {
        let big = 9_007_199_254_740_993_i64;
        let form = Settings::new().field(Field::integer("n", "N").value(big));
        let json = to_json(&form, "en");
        assert_eq!(json["sections"][0]["fields"][0]["value"], big.to_string());
        let input = json!({ "n": (big + 2).to_string() });
        let values = check(&form, input.as_object().unwrap()).unwrap();
        assert_eq!(values.int("n"), Some(big + 2));
    }

    #[test]
    fn a_secret_never_reaches_the_browser() {
        let form = Settings::new().field(Field::secret("s", "S").value("hunter2"));
        assert!(!to_json(&form, "en").to_string().contains("hunter2"));
    }
}
