//! Registered read-only release metadata delivery.
use super::{Language, identifier};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum PackageDomain {
    PackageRelease,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PackageBlueprint {
    domain: PackageDomain,
    pub name: String,
    pub language: Language,
}

impl PackageBlueprint {
    pub fn validate(&self) -> Result<(), String> {
        if self.language != Language::Python || !identifier(&self.name) {
            return Err("invalid_package_release_blueprint".into());
        }
        Ok(())
    }

    pub fn interface(&self) -> Value {
        json!({"schema":"development.interface/v1","domain":"package_release","name":self.name,
            "input":{"project":"public_pypi_name","version":"exact_published_version"},
            "output":{"project":"normalized","version":"exact","requires_python":"string_or_null"},
            "errors":["invalid_input","release_not_found","service_error"]})
    }

    pub fn system(&self, contract_sha: &str) -> Value {
        json!({"schema":"development.system/v1","interface_sha256":contract_sha,
            "language":self.language,"entry":"stdin_json_stdout_json",
            "components":[{"id":"input","owns":"validation"},
                {"id":"lookup","owns":"pypi_release_metadata","depends_on":["input"]},
                {"id":"output","owns":"metadata_projection","depends_on":["lookup"]}],
            "external_packages":[],"network":{"origin":"https://pypi.org","method":"GET","activation":"explicit"},
            "deployment":false})
    }

    pub fn source(&self) -> String {
        include_str!("pypi_release.py").into()
    }

    pub fn cases(&self) -> Vec<(Value, Value)> {
        [
            ("sampleproject", "4.0.0", ">=3.9"),
            ("packaging", "24.2", ">=3.8"),
        ]
        .into_iter()
        .map(|(project, version, python)| {
            (
                json!({"project":project,"version":version}),
                json!({"project":project,"version":version,"requires_python":python}),
            )
        })
        .collect()
    }

    pub fn invalid_cases(&self) -> Vec<Value> {
        vec![
            json!({"project":"invalid name","version":"24.2"}),
            json!({"project":"packaging","version":"latest"}),
            json!({"project":"packaging","version":"24.2","destination":"unregistered"}),
        ]
    }
}
