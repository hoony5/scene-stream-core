use boiled_development_kernel::Blueprint;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::{self, Read};

fn run() -> Result<(), String> {
    let mut input = Vec::new();
    io::stdin()
        .take(65537)
        .read_to_end(&mut input)
        .map_err(|e| e.to_string())?;
    if input.len() > 65536 {
        return Err("input bound".into());
    }
    let b: Blueprint = serde_json::from_slice(&input).map_err(|_| "invalid blueprint")?;
    b.validate()?;
    let contract = b.interface();
    let pin = format!("{:x}", Sha256::digest(contract.to_string().as_bytes()));
    let system = b.system(&pin);
    println!(
        "{}",
        json!({"schema":"development.standalone/v1","execution_authorized":false,"managed_executor_attached":false,"independent_qa":false,"model_requests":0,"artifacts":{"interface":contract,"system":system,"feature":{"schema":"development.source/v1","language":b.language(),"interface_sha256":pin,"source":b.source()}}})
    );
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(2)
    }
}
