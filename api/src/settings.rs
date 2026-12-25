//! Settings a plugin describes; Soul2Web draws the form, checks the input and calls back to save.

use soulshale_plugin::calls::Data;

use crate::label::Label;
use crate::protocol::read::{field, fields, list, optional};

/// The value of a setting.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Number(f64),
    Text(String),
    List(Vec<String>),
}

impl Value {
    pub fn to_data(&self) -> Data {
        match self {
            Value::Bool(v) => Data::from(*v),
            Value::Int(v) => Data::from(*v),
            Value::Number(v) => Data::from(*v),
            Value::Text(v) => Data::from(v),
            Value::List(v) => Data::List(v.iter().map(Data::from).collect()),
        }
    }

    pub fn from_data(data: &Data) -> Option<Value> {
        match data {
            Data::Bool(v) => Some(Value::Bool(*v)),
            Data::Int(v) => Some(Value::Int(*v)),
            Data::Float(v) => Some(Value::Number(*v)),
            Data::Text(v) => Some(Value::Text(v.clone())),
            Data::List(items) => Some(Value::List(
                items.iter().filter_map(|i| i.to().ok()).collect(),
            )),
            _ => None,
        }
    }
}

macro_rules! value_from {
    ($($from:ty => $variant:ident),*) => {$(
        impl From<$from> for Value {
            fn from(value: $from) -> Self {
                Value::$variant(value.into())
            }
        }
    )*};
}
value_from!(bool => Bool, i32 => Int, i64 => Int, u32 => Int, u16 => Int, f64 => Number,
    f32 => Number, String => Text, &str => Text, Vec<String> => List);

/// What a field is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Toggle,
    Integer,
    Number,
    Text,
    Multiline,
    /// Lines of text.
    List,
    Choice,
    /// A colour as `#rrggbb`.
    Color,
    /// Never sent to the browser; only a new value comes back.
    Secret,
    /// A kind of a newer crate; shown read-only.
    Unknown,
}

const KINDS: [(Kind, &str); 9] = [
    (Kind::Toggle, "toggle"),
    (Kind::Integer, "integer"),
    (Kind::Number, "number"),
    (Kind::Text, "text"),
    (Kind::Multiline, "multiline"),
    (Kind::List, "list"),
    (Kind::Choice, "choice"),
    (Kind::Color, "color"),
    (Kind::Secret, "secret"),
];

impl Kind {
    pub fn name(self) -> &'static str {
        KINDS
            .iter()
            .find(|(k, _)| *k == self)
            .map_or("unknown", |(_, n)| n)
    }

    fn named(name: &str) -> Kind {
        KINDS
            .iter()
            .find(|(_, n)| *n == name)
            .map_or(Kind::Unknown, |(k, _)| *k)
    }
}

/// One setting.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub key: String,
    pub kind: Kind,
    pub label: Label,
    pub help: Label,
    pub value: Option<Value>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub options: Vec<(String, Label)>,
    /// The most characters of a text or of one line of a list.
    pub max_length: Option<u32>,
    pub placeholder: String,
    pub restart: bool,
    pub readonly: bool,
    pub required: bool,
    /// A secret that has a value.
    pub set: bool,
}

impl Field {
    fn new(kind: Kind, key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field {
            key: key.into(),
            kind,
            label: label.into(),
            help: Label::default(),
            value: None,
            min: None,
            max: None,
            step: None,
            options: Vec::new(),
            max_length: None,
            placeholder: String::new(),
            restart: false,
            readonly: false,
            required: false,
            set: false,
        }
    }

    pub fn toggle(key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field::new(Kind::Toggle, key, label)
    }

    pub fn integer(key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field::new(Kind::Integer, key, label)
    }

    pub fn number(key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field::new(Kind::Number, key, label)
    }

    pub fn text(key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field::new(Kind::Text, key, label)
    }

    pub fn multiline(key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field::new(Kind::Multiline, key, label)
    }

    pub fn list(key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field::new(Kind::List, key, label)
    }

    pub fn color(key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field::new(Kind::Color, key, label)
    }

    /// A value the browser never gets, such as an API key. Say with [`Field::is_set`] whether
    /// there is one; `save` only gets it when somebody typed a new one.
    pub fn secret(key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field::new(Kind::Secret, key, label)
    }

    /// One of some values: `Field::choice("mode", "Mode").option("fast", "Fast")`.
    pub fn choice(key: impl Into<String>, label: impl Into<Label>) -> Field {
        Field::new(Kind::Choice, key, label)
    }

    #[must_use]
    pub fn option(mut self, value: impl Into<String>, label: impl Into<Label>) -> Self {
        self.options.push((value.into(), label.into()));
        self
    }

    /// The value it has now.
    #[must_use]
    pub fn value(mut self, value: impl Into<Value>) -> Self {
        self.value = Some(value.into());
        self
    }

    #[must_use]
    pub fn help(mut self, help: impl Into<Label>) -> Self {
        self.help = help.into();
        self
    }

    /// The bounds of a number, both included.
    #[must_use]
    pub fn range(mut self, min: impl Into<f64>, max: impl Into<f64>) -> Self {
        self.min = Some(min.into());
        self.max = Some(max.into());
        self
    }

    #[must_use]
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    #[must_use]
    pub fn max_length(mut self, characters: u32) -> Self {
        self.max_length = Some(characters);
        self
    }

    #[must_use]
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// A change takes effect after a restart.
    #[must_use]
    pub fn restart(mut self) -> Self {
        self.restart = true;
        self
    }

    #[must_use]
    pub fn readonly(mut self) -> Self {
        self.readonly = true;
        self
    }

    /// It must not be empty.
    #[must_use]
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    #[must_use]
    pub fn is_set(mut self, set: bool) -> Self {
        self.set = set;
        self
    }

    fn to_data(&self) -> Data {
        let options: Vec<Data> = self
            .options
            .iter()
            .map(|(value, label)| {
                fields([("value", Data::from(value)), ("label", label.to_data())])
            })
            .collect();
        // A secret's value stays with the plugin, whatever was set here.
        let value = self.value.as_ref().filter(|_| self.kind != Kind::Secret);
        fields([
            ("key", Data::from(&self.key)),
            ("type", Data::from(self.kind.name())),
            ("label", self.label.to_data()),
            ("help", self.help.to_data()),
            ("value", value.map_or(Data::Null, Value::to_data)),
            ("min", Data::from(self.min)),
            ("max", Data::from(self.max)),
            ("step", Data::from(self.step)),
            ("options", Data::List(options)),
            ("max_length", Data::from(self.max_length)),
            ("placeholder", Data::from(&self.placeholder)),
            ("restart", Data::from(self.restart)),
            ("readonly", Data::from(self.readonly)),
            ("required", Data::from(self.required)),
            ("set", Data::from(self.set)),
        ])
    }

    fn from_data(data: &Data) -> Field {
        let kind = Kind::named(&field::<String>(data, "type"));
        let key: String = field(data, "key");
        let mut out = Field::new(kind, key, Label::from_data(data.field("label")));
        out.help = Label::from_data(data.field("help"));
        out.value = data
            .field("value")
            .filter(|_| kind != Kind::Secret)
            .and_then(Value::from_data);
        out.min = optional(data, "min");
        out.max = optional(data, "max");
        out.step = optional(data, "step");
        out.options = list(data, "options")
            .iter()
            .map(|o| (field(o, "value"), Label::from_data(o.field("label"))))
            .collect();
        out.max_length = optional(data, "max_length");
        out.placeholder = field(data, "placeholder");
        out.restart = field(data, "restart");
        out.readonly = field(data, "readonly") || kind == Kind::Unknown;
        out.required = field(data, "required");
        out.set = field(data, "set");
        out
    }
}

/// A group of fields with a heading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub title: Label,
    pub description: Label,
    pub fields: Vec<Field>,
}

/// The settings form of a plugin.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub sections: Vec<Section>,
}

impl Settings {
    pub fn new() -> Settings {
        Settings::default()
    }

    /// Starts a section; fields added next belong to it.
    #[must_use]
    pub fn section(mut self, title: impl Into<Label>) -> Self {
        self.sections.push(Section {
            title: title.into(),
            ..Section::default()
        });
        self
    }

    /// Describes the current section.
    #[must_use]
    pub fn description(mut self, text: impl Into<Label>) -> Self {
        if let Some(section) = self.sections.last_mut() {
            section.description = text.into();
        }
        self
    }

    #[must_use]
    pub fn field(mut self, field: Field) -> Self {
        if self.sections.is_empty() {
            self.sections.push(Section::default());
        }
        if let Some(section) = self.sections.last_mut() {
            section.fields.push(field);
        }
        self
    }

    pub fn to_data(&self) -> Data {
        let sections = self.sections.iter().map(|section| {
            fields([
                ("title", section.title.to_data()),
                ("description", section.description.to_data()),
                (
                    "fields",
                    Data::List(section.fields.iter().map(Field::to_data).collect()),
                ),
            ])
        });
        fields([("sections", Data::List(sections.collect()))])
    }

    pub fn from_data(data: &Data) -> Settings {
        let sections = list(data, "sections").iter().map(|section| Section {
            title: Label::from_data(section.field("title")),
            description: Label::from_data(section.field("description")),
            fields: list(section, "fields")
                .iter()
                .map(Field::from_data)
                .collect(),
        });
        Settings {
            sections: sections.collect(),
        }
    }

    /// All fields of all sections.
    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        self.sections.iter().flat_map(|s| &s.fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outcome::{Saved, Values};

    #[test]
    fn settings_survive_the_wire_without_secrets() {
        let settings = Settings::new()
            .section("General")
            .field(Field::integer("radius", "Radius").range(1, 64).value(16))
            .field(
                Field::choice("mode", "Mode")
                    .option("fast", "Fast")
                    .value("fast"),
            )
            .field(
                Field::secret("key", "API key")
                    .value("hunter2")
                    .is_set(true),
            );
        let bytes = settings.to_data().encode().unwrap();
        assert!(!bytes.windows(7).any(|w| w == b"hunter2"));
        let back = Settings::from_data(&Data::decode(&bytes).unwrap());
        let fields: Vec<&Field> = back.fields().collect();
        assert_eq!(fields[0].value, Some(Value::Int(16)));
        assert_eq!((fields[0].min, fields[0].max), (Some(1.0), Some(64.0)));
        assert_eq!(fields[1].options[0].0, "fast");
        assert!(fields[2].set && fields[2].value.is_none());
    }

    #[test]
    fn a_field_of_a_newer_crate_is_read_only() {
        let data = soulshale_plugin::data!({ "key": "x", "type": "hologram" });
        let field = Field::from_data(&data);
        assert!(field.readonly && field.kind == Kind::Unknown);
    }

    #[test]
    fn values_and_answers_survive_the_wire() {
        let mut values = Values::default();
        values
            .0
            .insert("tags".into(), Value::List(vec!["a".into()]));
        assert_eq!(Values::from_data(Some(&values.to_data())), values);
        let saved = Saved::invalid("radius", "Too large").restart_needed();
        assert_eq!(Saved::from_data(&saved.to_data()), saved);
    }
}
