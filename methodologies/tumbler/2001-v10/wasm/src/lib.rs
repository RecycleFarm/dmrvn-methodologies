use base64::{engine::general_purpose::STANDARD, Engine};
use p256::ecdsa::{signature::Verifier, Signature, VerifyingKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use ::time::{Date, Month, PrimitiveDateTime, Time};
use x509_parser::prelude::*;

const DEVICE_POLICY: &str = include_str!("../../device-policy.json");
const MODEL_BYTES: usize = 30;
const MAX_INPUT_BYTES: usize = 512 * 1024;

fn invalid() -> Value {
    json!({ "verdict": "INVALID", "outputs": {} })
}

fn b64(value: &str) -> Result<Vec<u8>, ()> { STANDARD.decode(value).map_err(|_| ()) }

fn digest_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn timestamp_seconds(payload: &Value) -> Result<i64, ()> {
    let encoded = payload.get("timeStamp").and_then(Value::as_str).ok_or(())?;
    if encoded.len() != 14 { return Err(()); }
    let bytes = (0..14).step_by(2).map(|index| u8::from_str_radix(&encoded[index..index + 2], 16).map_err(|_| ()))
        .collect::<Result<Vec<_>, _>>()?;
    let year = u16::from_le_bytes([bytes[0], bytes[1]]) as i32;
    let month = Month::try_from(bytes[2]).map_err(|_| ())?;
    let date = Date::from_calendar_date(year, month, bytes[3]).map_err(|_| ())?;
    let time = Time::from_hms(bytes[4], bytes[5], bytes[6]).map_err(|_| ())?;
    Ok(PrimitiveDateTime::new(date, time).assume_utc().unix_timestamp())
}

fn payload_bytes(payload: &Value, counter: u32) -> Result<Vec<u8>, ()> {
    let timestamp = payload.get("timeStamp").and_then(Value::as_str).ok_or(())?;
    if timestamp.len() != 14 { return Err(()); }
    let mut bytes = Vec::with_capacity(47);
    for index in (0..14).step_by(2) { bytes.push(u8::from_str_radix(&timestamp[index..index + 2], 16).map_err(|_| ())?); }
    let tick = payload.get("elapsedTick").and_then(Value::as_u64).filter(|v| *v <= u32::MAX as u64).ok_or(())? as u32;
    let distance = payload.get("distance").and_then(Value::as_u64).filter(|v| *v <= u16::MAX as u64).ok_or(())? as u16;
    bytes.extend_from_slice(&tick.to_be_bytes());
    bytes.extend_from_slice(&distance.to_be_bytes());
    bytes.extend_from_slice(&counter.to_be_bytes());
    Ok(bytes)
}

fn verify_leaf_certificate(cert_der: &[u8], roots: &[String], timestamp: i64) -> Result<Vec<u8>, ()> {
    let (_, leaf) = X509Certificate::from_der(cert_der).map_err(|_| ())?;
    let validity = leaf.validity();
    if timestamp < validity.not_before.timestamp() || timestamp > validity.not_after.timestamp() { return Err(()); }
    let leaf_key = &leaf.tbs_certificate.subject_pki.subject_public_key.data;
    let leaf_verifying_key = VerifyingKey::from_sec1_bytes(leaf_key.as_ref()).map_err(|_| ())?;

    let mut issuer_verified = false;
    for encoded_root in roots {
        let root_der = b64(encoded_root)?;
        let (_, root) = X509Certificate::from_der(&root_der).map_err(|_| ())?;
        if leaf.tbs_certificate.issuer != root.tbs_certificate.subject { continue; }
        let root_validity = root.validity();
        if timestamp < root_validity.not_before.timestamp() || timestamp > root_validity.not_after.timestamp() { continue; }
        if root.tbs_certificate.subject_pki.algorithm.algorithm.to_id_string() != "1.2.840.10045.2.1" { continue; }
        if !root.basic_constraints().map_err(|_| ())?.is_some_and(|extension| extension.value.ca) { continue; }
        if leaf.signature_algorithm.algorithm.to_id_string() != "1.2.840.10045.4.3.2" { continue; }
        let root_key = VerifyingKey::from_sec1_bytes(root.tbs_certificate.subject_pki.subject_public_key.data.as_ref()).map_err(|_| ())?;
        let root_signature = Signature::from_der(leaf.signature_value.data.as_ref()).map_err(|_| ())?;
        if root_key.verify(leaf.tbs_certificate.as_ref(), &root_signature).is_ok() {
            issuer_verified = true;
            break;
        }
    }
    if !issuer_verified { return Err(()); }
    let curve_oid = leaf.tbs_certificate.subject_pki.algorithm.parameters.as_ref()
        .and_then(|parameter| parameter.as_oid().ok())
        .map(|oid| oid.to_id_string());
    if curve_oid.as_deref() != Some("1.2.840.10045.3.1.7") { return Err(()); }
    Ok(leaf_verifying_key.to_encoded_point(false).as_bytes().to_vec())
}

fn compute_methodology(input: &Value) -> Result<Value, ()> {
    let policy: Value = serde_json::from_str(DEVICE_POLICY).map_err(|_| ())?;
    if policy.get("schemaVersion").and_then(Value::as_u64) != Some(1)
        || policy.get("kind").and_then(Value::as_str) != Some("WASM_VERIFIED_TUMBLER_INPUTS_V1") { return Err(()); }
    let roots = policy.get("trustedCertificates").and_then(Value::as_array).ok_or(())?
        .iter().map(|entry| entry.as_str().map(str::to_owned).ok_or(())).collect::<Result<Vec<_>, _>>()?;
    let cert_der = b64(input.get("certificateDerBase64").and_then(Value::as_str).ok_or(())?)?;
    if cert_der.len() > 64 * 1024 { return Err(()); }
    let cert_hash = digest_hex(&cert_der);
    let items = input.get("items").and_then(Value::as_array)
        .filter(|a| a.len() >= 2 && a.len() <= 100 && a.len() % 2 == 0).ok_or(())?;
    if serde_json::to_vec(input).map_err(|_| ())?.len() > MAX_INPUT_BYTES { return Err(()); }
    let first_time = timestamp_seconds(items.first().and_then(|i| i.get("payload")).ok_or(())?)?;
    let public_key = verify_leaf_certificate(&cert_der, &roots, first_time)?;
    let verifying_key = VerifyingKey::from_sec1_bytes(&public_key).map_err(|_| ())?;
    let mut previous_counter = 0_u64;
    let mut previous_tick = None;
    let mut previous_time = None;
    let mut total_water_ml = 0_u64;
    let mut seen = HashSet::new();
    let mut model_name: Option<String> = None;
    let cert_hash_raw = Sha256::digest(&cert_der);

    for pair in items.chunks_exact(2) {
        let model = pair[0].get("model").and_then(Value::as_str).filter(|s| !s.is_empty() && s.is_ascii() && s.len() <= MODEL_BYTES).ok_or(())?;
        if pair.iter().any(|item| item.get("model").and_then(Value::as_str) != Some(model)) { return Err(()); }
        if model_name.as_deref().is_some_and(|previous| previous != model) { return Err(()); }
        model_name = Some(model.to_owned());
        let model_spec = policy.get("models").and_then(Value::as_array)
            .and_then(|models| models.iter().find(|entry| entry.get("model").and_then(Value::as_str) == Some(model)))
            .ok_or(())?;
        let max_distance = model_spec.get("maxDistance").and_then(Value::as_u64).filter(|v| *v > 0).ok_or(())?;
        let max_water_ml = model_spec.get("maxWaterMl").and_then(Value::as_u64).filter(|v| *v > 0).ok_or(())?;
        let mut distances = Vec::with_capacity(2);
        for item in pair {
            if item.get("certHash").and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref() != Some(cert_hash.as_str()) { return Err(()); }
            let counter = item.get("counter").and_then(Value::as_u64).filter(|v| *v > 0 && *v <= u32::MAX as u64).ok_or(())?;
            if counter <= previous_counter || (previous_counter > 0 && counter != previous_counter + 1) { return Err(()); }
            let payload = item.get("payload").ok_or(())?;
            let tick = payload.get("elapsedTick").and_then(Value::as_u64).filter(|v| *v <= u32::MAX as u64).ok_or(())?;
            if previous_tick.is_some_and(|prev| tick <= prev) { return Err(()); }
            let timestamp = timestamp_seconds(payload)?;
            if previous_time.is_some_and(|prev| timestamp <= prev) { return Err(()); }
            let distance = payload.get("distance").and_then(Value::as_u64).filter(|v| *v <= max_distance).ok_or(())?;
            let mut sign_bytes = payload_bytes(payload, counter as u32)?;
            sign_bytes.extend_from_slice(&cert_hash_raw);
            let mut model_bytes = vec![0_u8; MODEL_BYTES];
            model_bytes[..model.len()].copy_from_slice(model.as_bytes());
            sign_bytes.extend_from_slice(&model_bytes);
            let signature = Signature::from_der(&b64(item.get("signatureDerBase64").and_then(Value::as_str).ok_or(())?)?).map_err(|_| ())?;
            verifying_key.verify(&sign_bytes, &signature).map_err(|_| ())?;
            let source_key = format!("{}:{}", cert_hash, counter);
            if !seen.insert(source_key) { return Err(()); }
            previous_counter = counter;
            previous_tick = Some(tick);
            previous_time = Some(timestamp);
            distances.push(distance);
        }
        if distances[0] != 0 || distances[1] == 0 { return Err(()); }
        let scaled = distances[1].checked_mul(max_water_ml).ok_or(())?;
        let rounded = scaled.checked_add(max_distance / 2).ok_or(())? / max_distance;
        let water_ml = rounded.min(max_water_ml);
        if water_ml == 0 { return Err(()); }
        total_water_ml = total_water_ml.checked_add(water_ml).ok_or(())?;
    }
    if total_water_ml == 0 || total_water_ml > 1_000_000 { return Err(()); }
    let avoided_mg = (total_water_ml / 500).checked_mul(20_000).ok_or(())?;
    Ok(json!({ "verdict": "VALID", "outputs": {
        "carbonReducedMgCO2e": avoided_mg.to_string(),
        "methodology": { "verifiedWaterMl": total_water_ml }
    }}))
}

fn safe_compute(input: &Value) -> Result<Value, ()> { Ok(compute_methodology(input).unwrap_or_else(|_| invalid())) }

dmrvn_json_wasm_runtime::export_json_wasm_v2!(safe_compute);
