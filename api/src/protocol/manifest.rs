//! What a connected plugin says about itself (`describe`).

use soulshale_plugin::calls::Data;

use super::read::{field, fields, list, optional};
use crate::label::Label;

/// The answer of `describe`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub title: Label,
    pub description: Label,
    pub version: String,
    /// The permission node a user needs for this plugin; empty: `soul2web.admin`.
    pub permission: String,
    /// It has a settings form.
    pub settings: bool,
    /// It has a page at `/p/<id>/`.
    pub page: bool,
    /// It answers `http`.
    pub web: bool,
    /// Paths below `/p/<id>` that need no login; a path ending in `/` covers what is below.
    pub public: Vec<String>,
    /// Paths whose uploads the plugin takes piece by piece, of any size Soul2Web allows.
    pub uploads: Vec<String>,
    /// The most bytes of a request body it takes; 0: 1 MiB.
    pub max_body: u64,
    /// How many calls Soul2Web may make at once; 0: 4.
    pub concurrency: u32,
}

impl Manifest {
    pub fn to_data(&self) -> Data {
        let public: Vec<Data> = self.public.iter().map(Data::from).collect();
        fields([
            ("title", self.title.to_data()),
            ("description", self.description.to_data()),
            ("version", Data::from(&self.version)),
            ("permission", Data::from(&self.permission)),
            ("settings", Data::from(self.settings)),
            ("page", Data::from(self.page)),
            ("web", Data::from(self.web)),
            ("public", Data::List(public)),
            (
                "uploads",
                Data::List(self.uploads.iter().map(Data::from).collect()),
            ),
            (
                "max_body",
                Data::Int(i64::try_from(self.max_body).unwrap_or(i64::MAX)),
            ),
            ("concurrency", Data::from(self.concurrency)),
        ])
    }

    pub fn from_data(data: &Data) -> Manifest {
        Manifest {
            title: Label::from_data(data.field("title")),
            description: Label::from_data(data.field("description")),
            version: field(data, "version"),
            permission: field(data, "permission"),
            settings: field(data, "settings"),
            page: field(data, "page"),
            web: field(data, "web"),
            public: texts(data, "public"),
            uploads: texts(data, "uploads"),
            max_body: optional::<i64>(data, "max_body")
                .and_then(|n| u64::try_from(n).ok())
                .unwrap_or(0),
            concurrency: field(data, "concurrency"),
        }
    }
}

fn texts(data: &Data, name: &str) -> Vec<String> {
    list(data, name)
        .iter()
        .filter_map(|p| p.to::<String>().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_survives_the_wire() {
        let manifest = Manifest {
            title: Label::from("Shop").de("Laden"),
            permission: "shop.web".to_owned(),
            settings: true,
            public: vec!["/api/".to_owned()],
            max_body: 5 << 20,
            concurrency: 8,
            ..Manifest::default()
        };
        let bytes = manifest.to_data().encode().unwrap();
        let back = Manifest::from_data(&Data::decode(&bytes).unwrap());
        assert_eq!(back, manifest);
    }

    #[test]
    fn an_older_plugin_leaves_fields_out() {
        let manifest = Manifest::from_data(&soulshale_plugin::data!({ "title": "Old" }));
        assert_eq!(manifest.title.get("de"), "Old");
        assert!(!manifest.settings && !manifest.web && manifest.public.is_empty());
        assert_eq!(manifest.max_body, 0);
    }
}
