// Minimal real WebAssembly guest for hermetic host tests. No compiler target
// required. The request starts at 4096 and the response at 0.
fn length(mut n: usize) -> Vec<u8> {
    let mut bytes = vec![];
    while n >= 128 {
        bytes.push((n as u8 & 127) | 128);
        n >>= 7;
    }
    bytes.push(n as u8);
    bytes
}
pub fn section(module: &mut Vec<u8>, id: u8, payload: &[u8]) {
    module.push(id);
    module.extend(length(payload.len()));
    module.extend(payload);
}
pub fn module(manifest: &str, reply: &[u8], code: &[u8]) -> Vec<u8> {
    let mut bytes = b"\0asm\x01\0\0\0".to_vec();
    section(
        &mut bytes,
        0,
        &[b"\x0bkassiber.v1", manifest.as_bytes()].concat(),
    );
    section(
        &mut bytes,
        1,
        &[2, 0x60, 1, 0x7f, 1, 0x7f, 0x60, 0, 1, 0x7e],
    );
    section(&mut bytes, 3, &[2, 0, 1]);
    section(&mut bytes, 5, &[1, 0, 1]);
    section(
        &mut bytes,
        7,
        b"\x03\x06memory\x02\0\x0ekassiber_alloc\0\0\x0ckassiber_run\0\x01",
    );
    let mut body = vec![2, 5, 0, 0x41, 0x80, 0x20, 0x0b, (code.len() + 2) as u8, 0];
    body.extend(code);
    body.push(0x0b);
    section(&mut bytes, 10, &body);
    let mut data = vec![1, 0, 0x41, 0, 0x0b];
    data.extend(length(reply.len()));
    data.extend(reply);
    section(&mut bytes, 11, &data);
    bytes
}

// A fixed reply tests the host independently of any application or guest toolchain.
pub fn reply(manifest: &str, response: serde_json::Value) -> Vec<u8> {
    let bytes = serde_json::to_vec(&serde_json::json!({"Ok":response})).unwrap();
    assert!(bytes.len() <= 4096);
    let code = [0x42, (bytes.len() as u8) | 128, (bytes.len() >> 7) as u8];
    module(manifest, &bytes, &code)
}
