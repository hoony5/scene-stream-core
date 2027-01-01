//! Closed schema contract for the registered work-item database.
use super::{Language, identifier};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum DatabaseDomain {
    PostgresDatabase,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DatabaseBlueprint {
    domain: DatabaseDomain,
    pub name: String,
    pub language: Language,
    pub title_limit: u8,
}

impl DatabaseBlueprint {
    pub fn validate(&self) -> Result<(), String> {
        if self.language != Language::Postgresql
            || !identifier(&self.name)
            || self.name.starts_with("pg_")
            || !(16..=120).contains(&self.title_limit)
        {
            return Err("invalid_postgresql_work_items_blueprint".into());
        }
        Ok(())
    }

    pub fn interface(&self) -> Value {
        json!({"schema":"development.interface/v1","domain":"postgres_database","name":self.name,
            "database_version":19,"title_limit":self.title_limit,"primary_key":"id",
            "columns":{"id":"bigint","title":"text","status":"text"},
            "statuses":["open","done"],"default_status":"open"})
    }

    pub fn system(&self, contract_sha: &str) -> Value {
        json!({"schema":"development.system/v1","interface_sha256":contract_sha,
            "language":self.language,"entry":"postgresql_19_migration",
            "components":[{"id":"schema","owns":"work_item_storage_and_constraints"}],
            "external_packages":[],"network":false,"deployment":false})
    }

    pub fn source(&self) -> String {
        // Hex-encoded UTF-8 for Unicode White_Space. SQL_ASCII has no character
        // encoding for bytes above 127, so use its ASCII whitespace class.
        let blank_utf8_hex =
            "^(0[9a-d]|20|c285|c2a0|e19a80|e2808[0-9a]|e280a[89f]|e2819f|e38080)*$";
        format!(
            r#"CREATE TABLE "{}" (
    id bigint PRIMARY KEY,
    title text NOT NULL,
    status text NOT NULL DEFAULT 'open',
    CONSTRAINT work_item_title CHECK (
        char_length(title) <= {}
        AND CASE WHEN getdatabaseencoding() = 'SQL_ASCII' THEN title COLLATE "C" ~ '[^[:space:]]'
                 ELSE encode(convert_to(title, 'UTF8'), 'hex') COLLATE "C" !~ '{blank_utf8_hex}' END
    ),
    CONSTRAINT work_item_status CHECK (status IN ('open', 'done'))
);
"#,
            self.name, self.title_limit
        )
    }
}
