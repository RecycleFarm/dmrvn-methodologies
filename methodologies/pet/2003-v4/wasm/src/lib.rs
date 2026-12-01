use serde_json::{json, Value};

fn compute_methodology(input: &Value) -> Result<Value, ()> {
    let count = input.get("petBottleCount").and_then(Value::as_u64).ok_or(())?;
    if count == 0 || count > 100_000 { return Err(()) }
    let carbon_reduced_mg = count.checked_mul(20_000).ok_or(())?;
    Ok(json!({ "verdict": "VALID", "outputs": {
        "carbonReducedMgCO2e": carbon_reduced_mg.to_string(),
        "methodology": { "petBottleCount": count }
    }}))
}

dmrvn_json_wasm_runtime::export_json_wasm_v2!(compute_methodology);
