//! Puts the icon, the manifest and the version into the program.
//!
//! This works without the Windows SDK (`rc.exe`) and without MinGW (`windres`):
//! the resource section is written as a small COFF object, which both the GNU and
//! the MSVC linker accept.

use std::{env, fs, path::PathBuf};

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_VERSION: u32 = 16;
const RT_MANIFEST: u32 = 24;

const LANG_NEUTRAL: u32 = 0;
const LANG_EN_US: u32 = 0x0409;

struct Resource {
    kind: u32,
    id: u32,
    lang: u32,
    data: Vec<u8>,
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");

    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let x64 = env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64");
    if !windows || !x64 {
        println!("cargo:warning=GCC LITE only runs on 64-bit Windows.");
        return;
    }

    let ico = fs::read("assets/icon.ico").expect("assets/icon.ico");
    let manifest = fs::read("assets/app.manifest").expect("assets/app.manifest");

    let mut resources = icon_resources(&ico);
    resources.push(Resource { kind: RT_VERSION, id: 1, lang: LANG_EN_US, data: version_info() });
    resources.push(Resource { kind: RT_MANIFEST, id: 1, lang: LANG_EN_US, data: manifest });

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("gcc-lite-res.o");
    fs::write(&out, coff(resources)).expect("the resource object could not be written");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

// ---------------------------------------------------------------- icon

fn icon_resources(ico: &[u8]) -> Vec<Resource> {
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut list = Vec::new();
    // A group is the directory of the .ico file; only the last field is the two-byte
    // number of the icon instead of its place in the file.
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let entry = &ico[6 + 16 * i..22 + 16 * i];
        let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let at = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        let id = i as u32 + 1;
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&(id as u16).to_le_bytes());
        list.push(Resource { kind: RT_ICON, id, lang: LANG_NEUTRAL, data: ico[at..at + size].to_vec() });
    }
    list.push(Resource { kind: RT_GROUP_ICON, id: 1, lang: LANG_NEUTRAL, data: group });
    list
}

// ---------------------------------------------------------------- version

fn version_info() -> Vec<u8> {
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let part = |name: &str| -> u32 { env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(0) };
    let ms = part("CARGO_PKG_VERSION_MAJOR") << 16 | part("CARGO_PKG_VERSION_MINOR");
    let ls = part("CARGO_PKG_VERSION_PATCH") << 16;

    let mut fixed = Vec::new();
    // signature, version of the structure, file and product version, flags, NT Win32, application
    for v in [0xFEEF_04BD, 0x0001_0000, ms, ls, ms, ls, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0u32] {
        fixed.extend_from_slice(&v.to_le_bytes());
    }

    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "GCC LITE contributors"),
        ("FileDescription", "GCC LITE"),
        ("FileVersion", version.as_str()),
        ("InternalName", "gcc-lite"),
        ("LegalCopyright", "MIT License"),
        ("OriginalFilename", "gcc-lite.exe"),
        ("ProductName", "GCC LITE"),
        ("ProductVersion", version.as_str()),
        ("Comments", "Fans, lighting, drives and updates for GIGABYTE motherboards. Not affiliated with GIGABYTE."),
    ]
    .iter()
    .map(|(k, v)| {
        let value: Vec<u8> = utf16z(v);
        node(k, true, value.len() / 2, &value, &[])
    })
    .collect();

    let table = node("040904B0", true, 0, &[], &strings);
    let translation = node("Translation", false, 4, &[0x09, 0x04, 0xB0, 0x04], &[]);
    node(
        "VS_VERSION_INFO",
        false,
        fixed.len(),
        &fixed,
        &[node("StringFileInfo", true, 0, &[], &[table]), node("VarFileInfo", true, 0, &[], &[translation])],
    )
}

/// A node of the version tree: length, length of the value, type, name, value, children.
fn node(key: &str, text: bool, value_len: usize, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0u8; 2];
    b.extend_from_slice(&(value_len as u16).to_le_bytes());
    b.extend_from_slice(&u16::from(text).to_le_bytes());
    b.extend_from_slice(&utf16z(key));
    align(&mut b, 4);
    b.extend_from_slice(value);
    for child in children {
        align(&mut b, 4);
        b.extend_from_slice(child);
    }
    let len = b.len() as u16;
    b[..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn align(b: &mut Vec<u8>, to: usize) {
    while !b.len().is_multiple_of(to) {
        b.push(0);
    }
}

// ---------------------------------------------------------------- COFF

/// The same layout `cvtres.exe` makes: `.rsrc$01` is the tree, `.rsrc$02` the data.
fn coff(mut resources: Vec<Resource>) -> Vec<u8> {
    resources.sort_by_key(|r| (r.kind, r.id, r.lang));

    let mut kinds: Vec<(u32, Vec<&Resource>)> = Vec::new();
    for r in &resources {
        match kinds.last_mut() {
            Some((k, v)) if *k == r.kind => v.push(r),
            _ => kinds.push((r.kind, vec![r])),
        }
    }

    // Every pair of type and number has one language, so the tree has three levels.
    let n = resources.len();
    let root = 16 + 8 * kinds.len();
    let names: usize = kinds.iter().map(|(_, v)| 16 + 8 * v.len()).sum();
    let langs = 24 * n;
    let entries_at = root + names + langs;

    let mut dir = Vec::with_capacity(entries_at + 16 * n);
    let header = |dir: &mut Vec<u8>, ids: usize| {
        dir.extend_from_slice(&[0; 12]);
        dir.extend_from_slice(&0u16.to_le_bytes());
        dir.extend_from_slice(&(ids as u16).to_le_bytes());
    };
    let put = |dir: &mut Vec<u8>, a: u32, b: u32| {
        dir.extend_from_slice(&a.to_le_bytes());
        dir.extend_from_slice(&b.to_le_bytes());
    };
    const SUBDIR: u32 = 0x8000_0000;

    header(&mut dir, kinds.len());
    let mut at = root;
    for (kind, list) in &kinds {
        put(&mut dir, *kind, SUBDIR | at as u32);
        at += 16 + 8 * list.len();
    }
    let mut at = root + names;
    for (_, list) in &kinds {
        header(&mut dir, list.len());
        for r in list {
            put(&mut dir, r.id, SUBDIR | at as u32);
            at += 24;
        }
    }
    for (i, r) in resources.iter().enumerate() {
        header(&mut dir, 1);
        put(&mut dir, r.lang, (entries_at + 16 * i) as u32);
    }

    let mut data = Vec::new();
    let mut relocs = Vec::new();
    for r in &resources {
        align(&mut data, 8);
        relocs.push(dir.len() as u32);
        put(&mut dir, data.len() as u32, r.data.len() as u32);
        put(&mut dir, 0, 0);
        data.extend_from_slice(&r.data);
    }
    align(&mut data, 8);

    const HEADERS: usize = 20 + 2 * 40;
    const FLAGS: u32 = 0x4000_0040; // readable, initialised data
    let reloc_at = HEADERS + dir.len();
    let data_at = reloc_at + 10 * relocs.len();
    let symbols_at = data_at + data.len();

    let mut o = Vec::with_capacity(symbols_at + 64);
    o.extend_from_slice(&0x8664u16.to_le_bytes());
    o.extend_from_slice(&2u16.to_le_bytes());
    o.extend_from_slice(&0u32.to_le_bytes());
    o.extend_from_slice(&(symbols_at as u32).to_le_bytes());
    o.extend_from_slice(&2u32.to_le_bytes()); // number of symbols
    o.extend_from_slice(&[0; 4]);
    for (name, len, raw, rel, count) in
        [(b".rsrc$01", dir.len(), HEADERS, reloc_at, relocs.len()), (b".rsrc$02", data.len(), data_at, 0, 0)]
    {
        o.extend_from_slice(name);
        for v in [0, 0, len as u32, raw as u32, rel as u32, 0] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        o.extend_from_slice(&(count as u16).to_le_bytes());
        o.extend_from_slice(&0u16.to_le_bytes());
        o.extend_from_slice(&FLAGS.to_le_bytes());
    }
    o.extend_from_slice(&dir);
    for at in relocs {
        o.extend_from_slice(&at.to_le_bytes());
        o.extend_from_slice(&1u32.to_le_bytes()); // symbol of the section .rsrc$02
        o.extend_from_slice(&3u16.to_le_bytes()); // IMAGE_REL_AMD64_ADDR32NB
    }
    o.extend_from_slice(&data);
    for (name, section) in [(b".rsrc$01", 1u16), (b".rsrc$02", 2)] {
        o.extend_from_slice(name);
        o.extend_from_slice(&0u32.to_le_bytes());
        o.extend_from_slice(&section.to_le_bytes());
        o.extend_from_slice(&0u16.to_le_bytes());
        o.extend_from_slice(&[3, 0]); // static, no auxiliary record
    }
    o.extend_from_slice(&4u32.to_le_bytes()); // empty string table
    o
}
