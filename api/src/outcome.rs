//! What a form sends back and what the plugin answers.

use std::collections::BTreeMap;

use soulshale_plugin::calls::Data;

use crate::label::Label;
use crate::protocol::read::{field, fields};
use crate::settings::Value;

/// The changed values `save` gets, already checked against the fields' types and bounds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values(pub BTreeMap<String, Value>);

impl Values {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Value::Bool(v) => Some(*v),
            _ => None,
        }
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        match self.get(key)? {
            Value::Int(v) => Some(*v),
            _ => None,
        }
    }

    #[allow(clippy::cast_precision_loss)]
    pub fn number(&self, key: &str) -> Option<f64> {
        match self.get(key)? {
            Value::Number(v) => Some(*v),
            Value::Int(v) => Some(*v as f64),
            _ => None,
        }
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::Text(v) => Some(v),
            _ => None,
        }
    }

    pub fn list(&self, key: &str) -> Option<&[String]> {
        match self.get(key)? {
            Value::List(v) => Some(v),
            _ => None,
        }
    }

    pub fn to_data(&self) -> Data {
        Data::Fields(
            self.0
                .iter()
                .map(|(key, value)| (key.clone(), value.to_data()))
                .collect(),
        )
    }

    pub fn from_data(data: Option<&Data>) -> Values {
        let Some(Data::Fields(fields)) = data else {
            return Values::default();
        };
        let values = fields
            .iter()
            .filter_map(|(key, value)| Some((key.clone(), Value::from_data(value)?)));
        Values(values.collect())
    }
}

/// What `save` answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    /// Refused fields and why. With any of these, nothing counts as saved.
    pub errors: BTreeMap<String, Label>,
    /// Shown after saving, or above the errors.
    pub message: Label,
    pub restart: bool,
}

impl Saved {
    pub fn done() -> Saved {
        Saved::default()
    }

    /// Refuses one field.
    pub fn invalid(key: impl Into<String>, why: impl Into<Label>) -> Saved {
        Saved::default().error(key, why)
    }

    #[must_use]
    pub fn error(mut self, key: impl Into<String>, why: impl Into<Label>) -> Self {
        self.errors.insert(key.into(), why.into());
        self
    }

    #[must_use]
    pub fn message(mut self, text: impl Into<Label>) -> Self {
        self.message = text.into();
        self
    }

    /// The change takes effect after a restart.
    #[must_use]
    pub fn restart_needed(mut self) -> Self {
        self.restart = true;
        self
    }

    pub fn to_data(&self) -> Data {
        let errors = self
            .errors
            .iter()
            .map(|(key, why)| (key.clone(), why.to_data()));
        fields([
            ("errors", Data::Fields(errors.collect())),
            ("message", self.message.to_data()),
            ("restart", Data::from(self.restart)),
        ])
    }

    pub fn from_data(data: &Data) -> Saved {
        let errors = match data.field("errors") {
            Some(Data::Fields(errors)) => errors
                .iter()
                .map(|(key, why)| (key.clone(), Label::from_data(Some(why))))
                .collect(),
            _ => BTreeMap::new(),
        };
        Saved {
            errors,
            message: Label::from_data(data.field("message")),
            restart: field(data, "restart"),
        }
    }
}
