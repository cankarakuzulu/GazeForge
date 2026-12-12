use serde_json::Value;

pub fn chunks(bytes: &[u8]) -> Result<(Value, &[u8]), String> {
    let word = |at: usize| -> Result<u32, String> {
        Ok(u32::from_le_bytes(bytes.get(at..at + 4).ok_or("the file is shorter than a glb header")?.try_into().unwrap()))
    };
    if word(0)? != 0x4654_6C67 || word(4)? != 2 {
        return Err("not a glTF 2.0 binary".into());
    }
    let json_len = word(12)? as usize;
    let doc: Value = serde_json::from_slice(bytes.get(20..20 + json_len).ok_or("the JSON chunk is truncated")?).map_err(|e| e.to_string())?;
    let bin_len = word(20 + json_len)? as usize;
    let bin = bytes.get(28 + json_len..28 + json_len + bin_len).ok_or("the binary chunk is truncated")?;
    Ok((doc, bin))
}
