//! Embeds `assets/AppIcon.ico` into the Windows `jdi-desktop.exe` executable as Win32
//! `RT_GROUP_ICON` (#1) + `RT_ICON` resources using a pure-Rust `.res` writer (zero external `rc.exe` needed).

fn main() {
    println!("cargo:rerun-if-changed=../../assets/AppIcon.ico");
    println!("cargo:rerun-if-changed=../../assets/AppIconSource.png");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }

    let manifest_dir =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ico_path = manifest_dir.join("../../assets/AppIcon.ico");
    let Ok(ico_bytes) = std::fs::read(&ico_path) else {
        println!(
            "cargo:warning=AppIcon.ico not found at {}; skipping exe icon embedding",
            ico_path.display()
        );
        return;
    };

    if ico_bytes.len() < 6 {
        return;
    }
    let reserved = u16::from_le_bytes([ico_bytes[0], ico_bytes[1]]);
    let ico_type = u16::from_le_bytes([ico_bytes[2], ico_bytes[3]]);
    let count = u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 || ico_bytes.len() < 6 + count * 16 {
        return;
    }

    let mut res = Vec::<u8>::with_capacity(ico_bytes.len() + 1024);

    // 1. Mandatory 32-byte Win32 .res empty header record
    res.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x00, // DataSize = 0
        0x20, 0x00, 0x00, 0x00, // HeaderSize = 32
        0xFF, 0xFF, 0x00, 0x00, // Type = 0
        0xFF, 0xFF, 0x00, 0x00, // Name = 0
        0x00, 0x00, 0x00, 0x00, // DataVersion
        0x00, 0x00, // MemoryFlags
        0x00, 0x00, // LanguageId
        0x00, 0x00, 0x00, 0x00, // Version
        0x00, 0x00, 0x00, 0x00, // Characteristics
    ]);

    // 2. Write each RT_ICON (type = 3) and build GRPICONDIR body for RT_GROUP_ICON (type = 14)
    let mut grp = Vec::<u8>::with_capacity(6 + count * 14);
    grp.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    grp.extend_from_slice(&1u16.to_le_bytes()); // idType = 1 (icon)
    grp.extend_from_slice(&(count as u16).to_le_bytes()); // idCount

    for i in 0..count {
        let off = 6 + i * 16;
        let width = ico_bytes[off];
        let height = ico_bytes[off + 1];
        let color_count = ico_bytes[off + 2];
        let entry_reserved = ico_bytes[off + 3];
        let planes = u16::from_le_bytes([ico_bytes[off + 4], ico_bytes[off + 5]]);
        let bit_count = u16::from_le_bytes([ico_bytes[off + 6], ico_bytes[off + 7]]);
        let bytes_in_res = u32::from_le_bytes([
            ico_bytes[off + 8],
            ico_bytes[off + 9],
            ico_bytes[off + 10],
            ico_bytes[off + 11],
        ]) as usize;
        let img_offset = u32::from_le_bytes([
            ico_bytes[off + 12],
            ico_bytes[off + 13],
            ico_bytes[off + 14],
            ico_bytes[off + 15],
        ]) as usize;

        if img_offset + bytes_in_res > ico_bytes.len() {
            return;
        }
        let icon_id = (i + 1) as u16;
        let data = &ico_bytes[img_offset..img_offset + bytes_in_res];

        append_res_record(&mut res, 3 /* RT_ICON */, icon_id, data);

        // GRPICONDIRENTRY (14 bytes)
        grp.push(width);
        grp.push(height);
        grp.push(color_count);
        grp.push(entry_reserved);
        grp.extend_from_slice(&planes.to_le_bytes());
        grp.extend_from_slice(&bit_count.to_le_bytes());
        grp.extend_from_slice(&(bytes_in_res as u32).to_le_bytes());
        grp.extend_from_slice(&icon_id.to_le_bytes());
    }

    append_res_record(&mut res, 14 /* RT_GROUP_ICON */, 1, &grp);

    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let res_path = out_dir.join("jdi_app_icon.res");
    if std::fs::write(&res_path, &res).is_ok() {
        println!(
            "cargo:rustc-link-arg-bin=jdi-desktop={}",
            res_path.display()
        );
    }
}

fn append_res_record(buf: &mut Vec<u8>, res_type: u16, res_id: u16, data: &[u8]) {
    // Header is 32 bytes when both Type and Name are numeric IDs (0xFFFF + u16).
    buf.extend_from_slice(&(data.len() as u32).to_le_bytes()); // DataSize
    buf.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
    buf.extend_from_slice(&0xFFFFu16.to_le_bytes());
    buf.extend_from_slice(&res_type.to_le_bytes());
    buf.extend_from_slice(&0xFFFFu16.to_le_bytes());
    buf.extend_from_slice(&res_id.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    buf.extend_from_slice(&0x1030u16.to_le_bytes()); // MemoryFlags (MOVEABLE | PURE | DISCARDABLE)
    buf.extend_from_slice(&0x0409u16.to_le_bytes()); // LanguageId (en-US)
    buf.extend_from_slice(&0u32.to_le_bytes()); // Version
    buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    buf.extend_from_slice(data);
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}
