//! Embeds the application icon and version information into the executable.
//!
//! The GNU Rust toolchain installed with `--profile minimal` ships neither
//! `windres` nor `rc.exe`, so this script writes the COFF resource object
//! itself and hands it to the linker. A Windows resource object holds two
//! sections: `.rsrc$01` with the resource directory tree and `.rsrc$02` with
//! the resource data. Linkers merge `.rsrc$*` into the `.rsrc` section in name
//! order, and the data entries point at `.rsrc$02` through `ADDR32NB`
//! relocations.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_VERSION: u32 = 16;
const LANG_EN_US: u32 = 0x0409;

const SYMBOL_STATIC: u8 = 3;
const SECTION_INITIALIZED_DATA_READ: u32 = 0x4000_0040;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    let machine = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => 0x8664u16,
        Ok("aarch64") => 0xaa64,
        Ok("x86") => 0x014c,
        Ok(other) => {
            println!("cargo:warning=no icon embedded: unsupported architecture {other}");
            return;
        }
        Err(_) => return,
    };

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();

    let mut resources = Vec::new();

    let icon_bytes = fs::read(manifest_dir.join("assets/icon.ico")).expect("read assets/icon.ico");
    let images = parse_ico(&icon_bytes);

    for (i, image) in images.iter().enumerate() {
        resources.push(Resource { ty: RT_ICON, id: i as u32 + 1, lang: LANG_EN_US, data: image.data.clone() });
    }

    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes()); // reserved
    group.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    group.extend_from_slice(&(images.len() as u16).to_le_bytes());
    for (i, image) in images.iter().enumerate() {
        group.push(image.width);
        group.push(image.height);
        group.push(image.color_count);
        group.push(0); // reserved
        group.extend_from_slice(&image.planes.to_le_bytes());
        group.extend_from_slice(&image.bit_count.to_le_bytes());
        group.extend_from_slice(&(image.data.len() as u32).to_le_bytes());
        group.extend_from_slice(&(i as u16 + 1).to_le_bytes()); // icon id
    }
    resources.push(Resource { ty: RT_GROUP_ICON, id: 1, lang: LANG_EN_US, data: group });
    resources.push(Resource { ty: RT_VERSION, id: 1, lang: LANG_EN_US, data: version_info(&version) });

    let (table, data, data_offsets, relocs) = build_resource_tree(&resources);
    let object = build_coff(machine, &table, &data, &data_offsets, &relocs);

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let object_path = out_dir.join("float-trans.res.o");
    fs::write(&object_path, object).expect("write resource object");
    println!("cargo:rustc-link-arg-bins={}", object_path.display());
}

struct Resource {
    ty: u32,
    id: u32,
    lang: u32,
    data: Vec<u8>,
}

struct IconImage {
    width: u8,
    height: u8,
    color_count: u8,
    planes: u16,
    bit_count: u16,
    data: Vec<u8>,
}

fn parse_ico(bytes: &[u8]) -> Vec<IconImage> {
    assert!(bytes.len() >= 6, "assets/icon.ico is too small");
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    assert_eq!(u16_at(0), 0, "assets/icon.ico: bad reserved field");
    assert_eq!(u16_at(2), 1, "assets/icon.ico: not an icon file");
    let count = u16_at(4) as usize;
    assert!(bytes.len() >= 6 + count * 16, "assets/icon.ico: truncated directory");
    let mut images = Vec::with_capacity(count);
    for i in 0..count {
        let e = 6 + i * 16;
        let size = u32_at(e + 8) as usize;
        let offset = u32_at(e + 12) as usize;
        assert!(offset + size <= bytes.len(), "assets/icon.ico: truncated image");
        images.push(IconImage {
            width: bytes[e],
            height: bytes[e + 1],
            color_count: bytes[e + 2],
            planes: u16_at(e + 4),
            bit_count: u16_at(e + 6),
            data: bytes[offset..offset + size].to_vec(),
        });
    }
    images
}

enum Node {
    Dir(Vec<(u32, Node)>),
    Data { size: usize, res_index: usize },
}

/// Lays out the resource directory tree and the resource data separately.
/// Returns the table section, the data section, the data offset of each
/// resource (indexed by resource order) and the relocations needed for the
/// data entries as `(offset in table section, resource index)`.
fn build_resource_tree(resources: &[Resource]) -> (Vec<u8>, Vec<u8>, Vec<u32>, Vec<(u32, usize)>) {
    let mut data = Vec::new();
    let mut offsets = Vec::with_capacity(resources.len());
    for resource in resources {
        while data.len() % 8 != 0 {
            data.push(0);
        }
        offsets.push(data.len() as u32);
        data.extend_from_slice(&resource.data);
    }
    while data.len() % 8 != 0 {
        data.push(0);
    }

    let mut tree: BTreeMap<u32, BTreeMap<u32, BTreeMap<u32, usize>>> = BTreeMap::new();
    for (index, resource) in resources.iter().enumerate() {
        tree.entry(resource.ty).or_default().entry(resource.id).or_default().insert(resource.lang, index);
    }
    let root: Vec<(u32, Node)> = tree
        .into_iter()
        .map(|(ty, ids)| {
            let ids = ids
                .into_iter()
                .map(|(id, langs)| {
                    let langs = langs
                        .into_iter()
                        .map(|(lang, index)| {
                            (lang, Node::Data { size: resources[index].data.len(), res_index: index })
                        })
                        .collect();
                    (id, Node::Dir(langs))
                })
                .collect();
            (ty, Node::Dir(ids))
        })
        .collect();

    let mut table = Vec::new();
    let mut relocs = Vec::new();
    write_dir(&mut table, &mut relocs, &root);
    (table, data, offsets, relocs)
}

fn write_dir(out: &mut Vec<u8>, relocs: &mut Vec<(u32, usize)>, entries: &[(u32, Node)]) -> u32 {
    let base = out.len() as u32;
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    out.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    out.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    out.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes()); // NumberOfIdEntries
    let entry_start = out.len();
    out.resize(entry_start + entries.len() * 8, 0);

    for (i, (id, node)) in entries.iter().enumerate() {
        let field = entry_start + i * 8;
        let target = out.len() as u32;
        match node {
            Node::Dir(children) => {
                write_dir(out, relocs, children);
                out[field..field + 4].copy_from_slice(&id.to_le_bytes());
                out[field + 4..field + 8].copy_from_slice(&(target | 0x8000_0000).to_le_bytes());
            }
            Node::Data { size, res_index } => {
                out[field..field + 4].copy_from_slice(&id.to_le_bytes());
                out[field + 4..field + 8].copy_from_slice(&target.to_le_bytes());
                // IMAGE_RESOURCE_DATA_ENTRY; OffsetToData is an RVA filled in by the linker.
                let data_entry = out.len() as u32;
                out.extend_from_slice(&0u32.to_le_bytes());
                relocs.push((data_entry, *res_index));
                out.extend_from_slice(&(*size as u32).to_le_bytes());
                out.extend_from_slice(&0u32.to_le_bytes()); // CodePage
                out.extend_from_slice(&0u32.to_le_bytes()); // Reserved
            }
        }
    }
    base
}

fn build_coff(
    machine: u16,
    table: &[u8],
    data: &[u8],
    data_offsets: &[u32],
    relocs: &[(u32, usize)],
) -> Vec<u8> {
    const FILE_HEADER_SIZE: usize = 20;
    const SECTION_HEADER_SIZE: usize = 40;
    const SYMBOL_SIZE: usize = 18;
    const RELOC_SIZE: usize = 10;

    let align4 = |n: usize| (n + 3) & !3;

    let table_raw = align4(FILE_HEADER_SIZE + SECTION_HEADER_SIZE * 2);
    let reloc_raw = align4(table_raw + table.len());
    let data_raw = align4(reloc_raw + relocs.len() * RELOC_SIZE);
    let symbol_raw = align4(data_raw + data.len());
    let symbol_count = 4 + data_offsets.len();

    let mut out = Vec::new();
    // COFF file header.
    out.extend_from_slice(&machine.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // NumberOfSections
    out.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp (reproducible builds)
    out.extend_from_slice(&(symbol_raw as u32).to_le_bytes()); // PointerToSymbolTable
    out.extend_from_slice(&(symbol_count as u32).to_le_bytes()); // NumberOfSymbols
    out.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    out.extend_from_slice(&0x0100u16.to_le_bytes()); // Characteristics

    let section_header = |out: &mut Vec<u8>, name: &[u8; 8], raw: usize, size: usize, reloc: usize, nreloc: u16| {
        out.extend_from_slice(name);
        out.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
        out.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
        out.extend_from_slice(&(size as u32).to_le_bytes()); // SizeOfRawData
        out.extend_from_slice(&(raw as u32).to_le_bytes()); // PointerToRawData
        out.extend_from_slice(&(reloc as u32).to_le_bytes()); // PointerToRelocations
        out.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
        out.extend_from_slice(&nreloc.to_le_bytes()); // NumberOfRelocations
        out.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
        out.extend_from_slice(&SECTION_INITIALIZED_DATA_READ.to_le_bytes()); // Characteristics
    };
    section_header(&mut out, b".rsrc$01", table_raw, table.len(), reloc_raw, relocs.len() as u16);
    section_header(&mut out, b".rsrc$02", data_raw, data.len(), 0, 0);

    out.resize(table_raw, 0);
    out.extend_from_slice(table);
    out.resize(reloc_raw, 0);

    let reloc_type: u16 = match machine {
        0x8664 => 0x0003, // IMAGE_REL_AMD64_ADDR32NB
        0xaa64 => 0x0002, // IMAGE_REL_ARM64_ADDR32NB
        _ => 0x0007,      // IMAGE_REL_I386_DIR32NB
    };
    for &(offset, res_index) in relocs {
        out.extend_from_slice(&offset.to_le_bytes()); // VirtualAddress
        out.extend_from_slice(&((4 + res_index) as u32).to_le_bytes()); // SymbolTableIndex
        out.extend_from_slice(&reloc_type.to_le_bytes()); // Type
    }
    out.resize(data_raw, 0);
    out.extend_from_slice(data);
    out.resize(symbol_raw, 0);

    // Symbol table: section symbols with their auxiliary records, then one
    // symbol per resource data item.
    let symbol = |out: &mut Vec<u8>, name: &[u8; 8], value: u32, section: u16, aux: u8| {
        out.extend_from_slice(name);
        out.extend_from_slice(&value.to_le_bytes());
        out.extend_from_slice(&section.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // Type
        out.push(SYMBOL_STATIC); // StorageClass
        out.push(aux); // NumberOfAuxSymbols
    };
    let section_aux = |out: &mut Vec<u8>, length: u32, nreloc: u16| {
        out.extend_from_slice(&length.to_le_bytes()); // Length
        out.extend_from_slice(&nreloc.to_le_bytes()); // NumberOfRelocations
        out.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
        out.extend_from_slice(&0u32.to_le_bytes()); // CheckSum
        out.extend_from_slice(&0u16.to_le_bytes()); // Number
        out.push(0); // Selection
        out.extend_from_slice(&[0u8; 3]); // Unused
    };
    symbol(&mut out, b".rsrc$01", 0, 1, 1);
    section_aux(&mut out, table.len() as u32, relocs.len() as u16);
    symbol(&mut out, b".rsrc$02", 0, 2, 1);
    section_aux(&mut out, data.len() as u32, 0);
    for (index, &offset) in data_offsets.iter().enumerate() {
        let name = format!("$R{index:06X}");
        let name: [u8; 8] = name.as_bytes().try_into().expect("resource symbol name");
        symbol(&mut out, &name, offset, 2, 0);
    }

    // String table (empty).
    out.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(out.len(), symbol_raw + symbol_count * SYMBOL_SIZE + 4);
    out
}

fn parse_version(version: &str) -> (u16, u16, u16) {
    let mut parts = version
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
        .map(|part| part.parse::<u16>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// Builds the `VS_VERSION_INFO` resource for `Explorer -> Properties -> Details`.
fn version_info(version: &str) -> Vec<u8> {
    let (major, minor, patch) = parse_version(version);

    let mut fixed = Vec::with_capacity(52);
    fixed.extend_from_slice(&0xFEEF_04BDu32.to_le_bytes()); // signature
    fixed.extend_from_slice(&0x0001_0000u32.to_le_bytes()); // structure version
    fixed.extend_from_slice(&(((major as u32) << 16) | minor as u32).to_le_bytes()); // FileVersionMS
    fixed.extend_from_slice(&((patch as u32) << 16).to_le_bytes()); // FileVersionLS
    fixed.extend_from_slice(&(((major as u32) << 16) | minor as u32).to_le_bytes()); // ProductVersionMS
    fixed.extend_from_slice(&((patch as u32) << 16).to_le_bytes()); // ProductVersionLS
    fixed.extend_from_slice(&0x3Fu32.to_le_bytes()); // FileFlagsMask
    fixed.extend_from_slice(&0u32.to_le_bytes()); // FileFlags
    fixed.extend_from_slice(&0x0004_0004u32.to_le_bytes()); // FileOS: VOS_NT_WINDOWS32
    fixed.extend_from_slice(&1u32.to_le_bytes()); // FileType: VFT_APP
    fixed.extend_from_slice(&0u32.to_le_bytes()); // FileSubtype
    fixed.extend_from_slice(&0u32.to_le_bytes()); // FileDateMS
    fixed.extend_from_slice(&0u32.to_le_bytes()); // FileDateLS

    let strings = [
        ("FileDescription", "划词翻译"),
        ("FileVersion", version),
        ("InternalName", "float-trans"),
        ("LegalCopyright", "Copyright (c) 2026 float-trans contributors"),
        ("OriginalFilename", "float-trans.exe"),
        ("ProductName", "float-trans"),
        ("ProductVersion", version),
    ];
    let mut string_table_children = Vec::new();
    for (key, value) in strings {
        let value_utf16 = utf16z(value);
        let value_length = (value_utf16.len() / 2) as u16; // characters, including the NUL
        string_table_children.extend_from_slice(&version_node(value_length, 1, key, &value_utf16, &[]));
    }
    let string_table = version_node(0, 1, "040904B0", &[], &string_table_children);
    let string_file_info = version_node(0, 1, "StringFileInfo", &[], &string_table);

    // Translation: English (US), Unicode code page.
    let translation = version_node(4, 0, "Translation", &[0x09, 0x04, 0xB0, 0x04], &[]);
    let var_file_info = version_node(0, 1, "VarFileInfo", &[], &translation);

    let mut children = string_file_info;
    children.extend_from_slice(&var_file_info);
    version_node(52, 0, "VS_VERSION_INFO", &fixed, &children)
}

fn utf16z(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2 + 2);
    for unit in s.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn pad4(buf: &mut Vec<u8>) {
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn version_node(w_value_length: u16, w_type: u16, key: &str, value: &[u8], children: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // wLength, patched below
    out.extend_from_slice(&w_value_length.to_le_bytes());
    out.extend_from_slice(&w_type.to_le_bytes());
    out.extend_from_slice(&utf16z(key));
    pad4(&mut out);
    out.extend_from_slice(value);
    pad4(&mut out);
    out.extend_from_slice(children);
    pad4(&mut out);
    let length = out.len() as u16;
    out[0..2].copy_from_slice(&length.to_le_bytes());
    out
}
