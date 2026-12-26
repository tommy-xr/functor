/// The smallest valid .glb: header + a JSON chunk declaring an empty glTF 2.0
/// asset. Decodes to a Model with no meshes — the point is that the pipeline
/// PARSES it, which garbage bytes would not.
pub fn minimal_glb() -> Vec<u8> {
    let json = br#"{"asset":{"version":"2.0"}} "#;
    let mut out = b"glTF".to_vec();
    for word in [2, 20 + json.len() as u32, json.len() as u32] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(json);
    out
}
