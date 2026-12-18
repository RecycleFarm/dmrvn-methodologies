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
const CARBON_MG_PER_ML: u64 = 100;

fn invalid() -> Value {
    json!({ "verdict": "INVALID", "outputs": {} })
}

fn b64(value: &str) -> Result<Vec<u8>, ()> { STANDARD.decode(value).map_err(|_| ()) }

fn digest_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn measurement_time_seconds(encoded: &str, elapsed_tick: u32) -> Result<i64, ()> {
    if encoded.len() != 14 || !encoded.is_ascii() { return Err(()); }
    let bytes = (0..14).step_by(2).map(|index| u8::from_str_radix(&encoded[index..index + 2], 16).map_err(|_| ()))
        .collect::<Result<Vec<_>, _>>()?;
    let year = u16::from_le_bytes([bytes[0], bytes[1]]) as i32;
    let month = Month::try_from(bytes[2]).map_err(|_| ())?;
    let date = Date::from_calendar_date(year, month, bytes[3]).map_err(|_| ())?;
    let time = Time::from_hms(bytes[4], bytes[5], bytes[6]).map_err(|_| ())?;
    let base = PrimitiveDateTime::new(date, time).assume_utc().unix_timestamp();
    base.checked_add(i64::from(elapsed_tick)).ok_or(())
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

fn verify_leaf_certificate(cert_der: &[u8], roots: &[String], earliest: i64, latest: i64) -> Result<Vec<u8>, ()> {
    let (_, leaf) = X509Certificate::from_der(cert_der).map_err(|_| ())?;
    let validity = leaf.validity();
    if earliest < validity.not_before.timestamp() || latest > validity.not_after.timestamp() { return Err(()); }
    let leaf_key = &leaf.tbs_certificate.subject_pki.subject_public_key.data;
    let leaf_verifying_key = VerifyingKey::from_sec1_bytes(leaf_key.as_ref()).map_err(|_| ())?;

    let mut issuer_verified = false;
    for encoded_root in roots {
        let root_der = b64(encoded_root)?;
        let (_, root) = X509Certificate::from_der(&root_der).map_err(|_| ())?;
        if leaf.tbs_certificate.issuer != root.tbs_certificate.subject { continue; }
        let root_validity = root.validity();
        if earliest < root_validity.not_before.timestamp() || latest > root_validity.not_after.timestamp() { continue; }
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
        .filter(|a| (2..=100).contains(&a.len())).ok_or(())?;
    if serde_json::to_vec(input).map_err(|_| ())?.len() > MAX_INPUT_BYTES { return Err(()); }
    let mut event_timestamps = Vec::with_capacity(items.len());
    let mut earliest_timestamp = i64::MAX;
    let mut latest_timestamp = i64::MIN;
    for item in items {
        let payload = item.get("payload").ok_or(())?;
        let encoded = payload.get("timeStamp").and_then(Value::as_str).ok_or(())?;
        let tick = payload.get("elapsedTick").and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok()).ok_or(())?;
        let timestamp = measurement_time_seconds(encoded, tick)?;
        earliest_timestamp = earliest_timestamp.min(timestamp);
        latest_timestamp = latest_timestamp.max(timestamp);
        event_timestamps.push(timestamp);
    }
    let public_key = verify_leaf_certificate(&cert_der, &roots, earliest_timestamp, latest_timestamp)?;
    let verifying_key = VerifyingKey::from_sec1_bytes(&public_key).map_err(|_| ())?;
    let mut seen_counters = HashSet::new();
    let cert_hash_raw = Sha256::digest(&cert_der);

    let model = items[0].get("model").and_then(Value::as_str).filter(|s| !s.is_empty() && s.is_ascii() && s.len() <= MODEL_BYTES).ok_or(())?;
    let model_spec = policy.get("models").and_then(Value::as_array)
        .and_then(|models| models.iter().find(|entry| entry.get("model").and_then(Value::as_str) == Some(model)))
        .ok_or(())?;
    let conversion_distance = model_spec.get("conversionDistance").and_then(Value::as_u64).filter(|v| *v > 0).ok_or(())?;
    let max_accepted_distance = model_spec.get("maxAcceptedDistance").and_then(Value::as_u64).filter(|v| *v > 0).ok_or(())?;
    let conversion_water_ml = model_spec.get("conversionWaterMl").and_then(Value::as_u64).filter(|v| *v > 0).ok_or(())?;
    let max_water_ml = model_spec.get("maxWaterMl").and_then(Value::as_u64).filter(|v| *v > 0).ok_or(())?;
    let cap_height = model_spec.get("capHeightMm").and_then(Value::as_u64).ok_or(())?;
    let mut measurements = Vec::with_capacity(items.len());
    for (item, timestamp) in items.iter().zip(event_timestamps) {
        if item.get("model").and_then(Value::as_str) != Some(model) { return Err(()); }
        if item.get("certHash").and_then(Value::as_str).map(str::to_ascii_lowercase).as_deref() != Some(cert_hash.as_str()) { return Err(()); }
        let counter = item.get("counter").and_then(Value::as_u64).filter(|v| *v > 0 && *v <= u32::MAX as u64).ok_or(())?;
        if !seen_counters.insert(counter) { return Err(()); }
        let payload = item.get("payload").ok_or(())?;
        let raw_distance = payload.get("distance").and_then(Value::as_u64)
            .filter(|v| *v <= u16::MAX as u64).ok_or(())?;
        let distance = raw_distance.saturating_sub(cap_height);
        if distance > max_accepted_distance { return Err(()); }
        let mut sign_bytes = payload_bytes(payload, counter as u32)?;
        sign_bytes.extend_from_slice(&cert_hash_raw);
        let mut model_bytes = vec![0_u8; MODEL_BYTES];
        model_bytes[..model.len()].copy_from_slice(model.as_bytes());
        sign_bytes.extend_from_slice(&model_bytes);
        let signature = Signature::from_der(&b64(item.get("signatureDerBase64").and_then(Value::as_str).ok_or(())?)?).map_err(|_| ())?;
        verifying_key.verify(&sign_bytes, &signature).map_err(|_| ())?;
        measurements.push((timestamp, distance.min(conversion_distance)));
    }
    let total_water_ml = calculate_water_ml(&mut measurements, conversion_distance, conversion_water_ml, max_water_ml)?;
    let avoided_mg = total_water_ml.checked_mul(CARBON_MG_PER_ML).ok_or(())?;
    Ok(json!({ "verdict": "VALID", "outputs": {
        "carbonReducedMgCO2e": avoided_mg.to_string(),
        "methodology": { "verifiedWaterMl": total_water_ml }
    }}))
}

fn calculate_water_ml(measurements: &mut [(i64, u64)], conversion_distance: u64, conversion_water_ml: u64, max_water_ml: u64) -> Result<u64, ()> {
    measurements.sort_unstable_by_key(|&(timestamp, _)| timestamp);
    let mut total_water_ml = 0_u64;
    for pair in measurements.windows(2) {
        if pair[0].0 == pair[1].0 { return Err(()); }
        let distance_delta = pair[1].1.saturating_sub(pair[0].1);
        let scaled = distance_delta.checked_mul(conversion_water_ml).ok_or(())?;
        let rounded = scaled.checked_add(conversion_distance / 2).ok_or(())? / conversion_distance;
        let water_ml = rounded.min(max_water_ml);
        total_water_ml = total_water_ml.checked_add(water_ml).ok_or(())?;
    }
    if total_water_ml > 1_000_000 { return Err(()); }
    Ok(total_water_ml)
}

fn safe_compute(input: &Value) -> Result<Value, ()> { Ok(compute_methodology(input).unwrap_or_else(|_| invalid())) }

dmrvn_json_wasm_runtime::export_json_wasm_v2!(safe_compute);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measurement_time_adds_elapsed_seconds_across_calendar_boundaries() {
        let next_day = measurement_time_seconds("ea070c13000000", 0).unwrap();
        assert_eq!(measurement_time_seconds("ea070c12173b3b", 1), Ok(next_day));
        assert!(measurement_time_seconds("ea070c12173b3b", 2).unwrap() > next_day);
        assert!(measurement_time_seconds("ea07021e000000", 0).is_err());
    }

    #[test]
    fn consumption_uses_measurement_time_not_input_position() {
        let stamp = "ea070c12001c0f";
        let early = measurement_time_seconds(stamp, 11).unwrap();
        let late = measurement_time_seconds(stamp, 29).unwrap();
        let mut measurements = [(late, 180_u64.saturating_sub(37)), (early, 36_u64.saturating_sub(37))];
        assert_eq!(calculate_water_ml(&mut measurements, 160, 500, 500), Ok(447));
        assert!(calculate_water_ml(&mut [(early, 0), (early, 160)], 160, 500, 500).is_err());
    }

    #[test]
    fn signed_measurements_allow_shuffling_and_ignore_refills() {
        let vectors: Value = serde_json::from_str(include_str!("../../vectors.json")).unwrap();
        let mut input = vectors[0]["inputs"].clone();
        let items = input["items"].as_array().unwrap().clone();
        input["items"] = json!([items[3], items[0], items[2], items[1]]);
        assert_eq!(compute_methodology(&input).unwrap(), vectors[0]["expectedOutputs"]);
        input["items"] = json!([items[1], items[2]]);
        let result = compute_methodology(&input).unwrap();
        assert_eq!(result["verdict"], "VALID");
        assert_eq!(result["outputs"]["methodology"]["verifiedWaterMl"], 0);
        assert_eq!(result["outputs"]["carbonReducedMgCO2e"], "0");
    }
}
