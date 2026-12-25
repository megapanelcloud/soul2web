//! Texts the web interface shows, optionally in more than one language.

use std::collections::BTreeMap;

use soulshale_plugin::calls::Data;

/// A text with translations: `Label::from("Radius").de("Radius (Blöcke)")`. The first text is
/// English and shown when the user's language is missing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Label {
    pub text: String,
    /// Other languages by their code (`de`).
    pub other: BTreeMap<String, String>,
}

impl Label {
    /// Adds the German text.
    #[must_use]
    pub fn de(self, text: impl Into<String>) -> Self {
        self.lang("de", text)
    }

    /// Adds the text of a language (`fr`).
    #[must_use]
    pub fn lang(mut self, code: impl Into<String>, text: impl Into<String>) -> Self {
        self.other.insert(code.into(), text.into());
        self
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.other.is_empty()
    }

    /// The text for a language code, else the English one.
    pub fn get(&self, lang: &str) -> &str {
        self.other.get(lang).unwrap_or(&self.text)
    }

    pub(crate) fn to_data(&self) -> Data {
        if self.other.is_empty() {
            return Data::from(self.text.as_str());
        }
        let mut fields: BTreeMap<String, Data> = self
            .other
            .iter()
            .map(|(code, text)| (code.clone(), Data::from(text)))
            .collect();
        fields.insert("en".to_owned(), Data::from(&self.text));
        Data::Fields(fields)
    }

    /// Reads a text or a map of languages; anything else is empty.
    pub(crate) fn from_data(data: Option<&Data>) -> Label {
        match data {
            Some(Data::Text(text)) => Label::from(text.as_str()),
            Some(Data::Fields(fields)) => {
                let mut label = Label::default();
                for (code, value) in fields {
                    let Data::Text(text) = value else { continue };
                    if code == "en" {
                        label.text.clone_from(text);
                    } else {
                        label.other.insert(code.clone(), text.clone());
                    }
                }
                label
            }
            _ => Label::default(),
        }
    }
}

impl From<&str> for Label {
    fn from(text: &str) -> Self {
        Label {
            text: text.to_owned(),
            other: BTreeMap::new(),
        }
    }
}

impl From<String> for Label {
    fn from(text: String) -> Self {
        Label {
            text,
            other: BTreeMap::new(),
        }
    }
}
