use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Un símbolo importado de una DLL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFunction {
    /// Nombre de la función si se importa por nombre; None si es por ordinal.
    pub name: Option<String>,
    /// Número de ordinal si se importa por ordinal.
    pub ordinal: Option<u16>,
}

/// Una DLL importada por el ejecutable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportEntry {
    pub dll: String,
    pub functions: Vec<ImportFunction>,
}

/// Límite de bytes totales a leer para importaciones (evita lecturas sin acotar).
const MAX_IMPORT_READ_BYTES: usize = 8 * 1024 * 1024; // 8 MB
/// Límite de DLLs importadas a reportar.
const MAX_IMPORT_DLLS: usize = 256;
/// Límite de funciones por DLL.
const MAX_IMPORT_FUNCS_PER_DLL: usize = 2048;

/// Convierte un RVA (Relative Virtual Address) a offset de archivo usando la tabla de secciones.
fn rva_to_offset(sections: &[SectionHeader], rva: u32) -> Option<u64> {
    for s in sections {
        // El rango virtual de la sección usa el mayor de VirtualSize y SizeOfRawData para lectura segura.
        let vsize = s.virtual_size.max(s.size_of_raw_data);
        if rva >= s.virtual_address && rva < s.virtual_address.saturating_add(vsize) {
            return Some(s.pointer_to_raw_data as u64 + (rva - s.virtual_address) as u64);
        }
    }
    None
}

/// Lee una cadena null-terminated desde un offset de archivo, con límite de bytes.
fn read_cstring(f: &mut File, mut offset: u64, max_len: usize) -> Option<String> {
    let mut bytes = Vec::new();
    let mut read = 0usize;
    while read < max_len {
        let mut b = [0u8; 1];
        f.seek(SeekFrom::Start(offset)).ok()?;
        if f.read_exact(&mut b).is_err() {
            break;
        }
        if b[0] == 0 {
            break;
        }
        bytes.push(b[0]);
        offset += 1;
        read += 1;
    }
    if bytes.is_empty() {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Cabecera de sección PE (40 bytes).
#[derive(Debug, Clone)]
struct SectionHeader {
    virtual_address: u32,
    virtual_size: u32,
    size_of_raw_data: u32,
    pointer_to_raw_data: u32,
}

/// Parsea la tabla de importaciones de un PE.
/// Devuelve las DLL importadas y sus funciones (por nombre u ordinal).
pub fn parse_pe_imports(path: &Path) -> Result<Vec<ImportEntry>, String> {
    let mut f = File::open(path).map_err(|e| format!("open pe: {e}"))?;

    // --- DOS header ---
    let mut mz = [0u8; 64];
    f.read_exact(&mut mz).map_err(|e| format!("read dos header: {e}"))?;
    if mz[0] != b'M' || mz[1] != b'Z' {
        return Err("not a PE file (no MZ signature)".into());
    }
    let pe_off = u32::from_le_bytes([mz[0x3C], mz[0x3D], mz[0x3E], mz[0x3F]]) as u64;

    // --- PE signature + COFF ---
    f.seek(SeekFrom::Start(pe_off)).map_err(|e| format!("seek pe sig: {e}"))?;
    let mut sig = [0u8; 4];
    f.read_exact(&mut sig).map_err(|e| format!("read pe sig: {e}"))?;
    if &sig != b"PE\0\0" {
        return Err("not a PE file (no PE signature)".into());
    }
    let mut coff = [0u8; 20];
    f.read_exact(&mut coff).map_err(|e| format!("read coff: {e}"))?;
    let _machine = u16::from_le_bytes([coff[0], coff[1]]);
    let num_sections = u16::from_le_bytes([coff[2], coff[3]]) as usize;
    let opt_size = u16::from_le_bytes([coff[16], coff[17]]) as usize;

    // --- Optional header ---
    if opt_size < 2 {
        // No optional header -> no data directories -> no imports.
        return Ok(Vec::new());
    }
    let mut opt = vec![0u8; opt_size.min(256)];
    f.read_exact(&mut opt).map_err(|e| format!("read opt header: {e}"))?;
    let magic = u16::from_le_bytes([opt[0], opt[1]]);
    let is_pe32p = magic == 0x20b;

    // NumberOfRvaAndSizes en optional header (offset 92 PE32, 108 PE32+).
    let num_rva_off = if is_pe32p { 108 } else { 92 };
    if opt.len() <= num_rva_off + 7 {
        return Err("optional header too small for data directories".into());
    }
    let num_rva = u32::from_le_bytes([opt[num_rva_off], opt[num_rva_off + 1], opt[num_rva_off + 2], opt[num_rva_off + 3]]) as usize;

    // Data directory offset: 112 PE32, 128 PE32+.
    let dd_off = if is_pe32p { 128 } else { 112 };
    const IMPORT_DIR_INDEX: usize = 1; // IMAGE_DIRECTORY_ENTRY_IMPORT

    let mut import_rva: Option<u32> = None;
    if num_rva > IMPORT_DIR_INDEX && opt.len() >= dd_off + (IMPORT_DIR_INDEX + 1) * 8 {
        let entry_off = dd_off + IMPORT_DIR_INDEX * 8;
        import_rva = Some(u32::from_le_bytes([
            opt[entry_off], opt[entry_off + 1], opt[entry_off + 2], opt[entry_off + 3],
        ]));
    }

    let _import_size = if num_rva > IMPORT_DIR_INDEX && opt.len() >= dd_off + (IMPORT_DIR_INDEX + 1) * 8 + 4 {
        let entry_off = dd_off + IMPORT_DIR_INDEX * 8 + 4;
        Some(u32::from_le_bytes([
            opt[entry_off], opt[entry_off + 1], opt[entry_off + 2], opt[entry_off + 3],
        ]))
    } else {
        None
    };

    // --- Section table ---
    let section_table_start = pe_off
        + 4 // PE sig
        + 20 // COFF
        + opt_size as u64;
    let mut sections = Vec::with_capacity(num_sections);
    for i in 0..num_sections {
        let sec_off = section_table_start + (i as u64) * 40;
        f.seek(SeekFrom::Start(sec_off)).map_err(|e| format!("seek section {i}: {e}"))?;
        let mut sec = [0u8; 40];
        f.read_exact(&mut sec).map_err(|e| format!("read section {i}: {e}"))?;
        let virtual_address = u32::from_le_bytes([sec[12], sec[13], sec[14], sec[15]]);
        let virtual_size = u32::from_le_bytes([sec[8], sec[9], sec[10], sec[11]]);
        let size_of_raw_data = u32::from_le_bytes([sec[16], sec[17], sec[18], sec[19]]);
        let pointer_to_raw_data = u32::from_le_bytes([sec[20], sec[21], sec[22], sec[23]]);
        sections.push(SectionHeader {
            virtual_address,
            virtual_size,
            size_of_raw_data,
            pointer_to_raw_data,
        });
    }

    let Some(import_rva) = import_rva else {
        return Ok(Vec::new()); // No import directory
    };
    if import_rva == 0 {
        return Ok(Vec::new());
    }

    let import_offset = rva_to_offset(&sections, import_rva).ok_or_else(|| {
        format!("import RVA 0x{import_rva:08X} not inside any section")
    })?;

    // --- Import descriptors (20 bytes each), terminated by all-zero entry ---
    let mut out: Vec<ImportEntry> = Vec::new();
    let mut desc_offset = import_offset as u64;
    let mut read_bytes = 0u64;

    while out.len() < MAX_IMPORT_DLLS && read_bytes < MAX_IMPORT_READ_BYTES as u64 {
        if read_bytes + 20 > MAX_IMPORT_READ_BYTES as u64 {
            break;
        }
        let mut desc = [0u8; 20];
        f.seek(SeekFrom::Start(desc_offset)).map_err(|e| format!("seek import desc: {e}"))?;
        match f.read_exact(&mut desc) {
            Ok(()) => {}
            Err(_) => break,
        }
        read_bytes += 20;

        let original_first_thunk = u32::from_le_bytes([desc[0], desc[1], desc[2], desc[3]]);
        let _time_date_stamp = u32::from_le_bytes([desc[4], desc[5], desc[6], desc[7]]);
        let _forwarder_chain = u32::from_le_bytes([desc[8], desc[9], desc[10], desc[11]]);
        let name_rva = u32::from_le_bytes([desc[12], desc[13], desc[14], desc[15]]);
        let first_thunk = u32::from_le_bytes([desc[16], desc[17], desc[18], desc[19]]);

        // All-zero descriptor = end of import directory.
        if desc == [0u8; 20] {
            break;
        }

        let dll_name_rva = if name_rva == 0 { first_thunk } else { name_rva };
        let dll_offset = rva_to_offset(&sections, dll_name_rva).ok_or_else(|| {
            format!("DLL name RVA 0x{name_rva:08X} not inside any section")
        })?;
        let dll_name = read_cstring(&mut f, dll_offset as u64, 256).unwrap_or_else(|| "unknown.dll".to_string());

        // Thunk array: OriginalFirstThunk (INT) if present, else FirstThunk (IAT).
        let thunk_rva = if original_first_thunk != 0 { original_first_thunk } else { first_thunk };
        if thunk_rva == 0 {
            out.push(ImportEntry { dll: dll_name, functions: Vec::new() });
            desc_offset += 20;
            continue;
        }

        let thunk_offset = rva_to_offset(&sections, thunk_rva).ok_or_else(|| {
            format!("thunk RVA 0x{thunk_rva:08X} not inside any section")
        })?;

        // is_pe32p == true => PE32+ (64-bit) => 8-byte pointers
        let ptr_size = if is_pe32p { 8 } else { 4 };
        let ordinal_flag: u64 = if is_pe32p { 0x8000_0000_0000_0000u64 } else { 0x8000_0000u32 as u64 };

        let mut functions: Vec<ImportFunction> = Vec::new();
        let mut thunk_off = thunk_offset as u64;
        let mut thunk_read = 0u64;

        while functions.len() < MAX_IMPORT_FUNCS_PER_DLL && thunk_read < MAX_IMPORT_READ_BYTES as u64 {
            if thunk_read + ptr_size as u64 > MAX_IMPORT_READ_BYTES as u64 {
                break;
            }
            f.seek(SeekFrom::Start(thunk_off)).map_err(|e| format!("seek thunk: {e}"))?;
            let mut thunk_buf = vec![0u8; ptr_size];
            match f.read_exact(&mut thunk_buf) {
                Ok(()) => {}
                Err(_) => break,
            }
            thunk_read += ptr_size as u64;
            thunk_off += ptr_size as u64;

            let thunk_value = if is_pe32p {
                u64::from_le_bytes([
                    thunk_buf[0], thunk_buf[1], thunk_buf[2], thunk_buf[3],
                    thunk_buf[4], thunk_buf[5], thunk_buf[6], thunk_buf[7],
                ])
            } else {
                u32::from_le_bytes([thunk_buf[0], thunk_buf[1], thunk_buf[2], thunk_buf[3]]) as u64
            };


            if thunk_value == 0 {
                break; // End of import address table for this DLL
            }

            if thunk_value & ordinal_flag != 0 {
                // Import by ordinal.
                let ordinal = (thunk_value & 0xFFFF) as u16;
                functions.push(ImportFunction { name: None, ordinal: Some(ordinal) });
            } else {
                // Import by name: RVA to IMAGE_IMPORT_BY_NAME { Hint u16, Name cstring }.
                let by_name_rva = thunk_value as u32;
                let by_name_offset = rva_to_offset(&sections, by_name_rva).ok_or_else(|| {
                    format!("import-by-name RVA 0x{by_name_rva:08X} not inside any section")
                })?;
                // Skip hint (2 bytes), read name.
                let name_offset = by_name_offset as u64 + 2;
                let name = read_cstring(&mut f, name_offset, 256).unwrap_or_else(|| "unknown".to_string());
                functions.push(ImportFunction { name: Some(name), ordinal: None });
            }
        }

        out.push(ImportEntry { dll: dll_name, functions });
        desc_offset += 20;
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_pe_with_imports(suffix: &str) -> std::path::PathBuf {
        // Construye un PE32+ mínimo válido con:
        // 1 sección (.text) + tabla de secciones + import directory con 1 DLL y 2 funciones (1 por nombre, 1 por ordinal).
        let mut buf = vec![0u8; 0x5000]; // 20 KB, enough for RVA 0x4000 + data

        // DOS header
        buf[0] = b'M'; buf[1] = b'Z';
        let pe_off: u32 = 256;
        buf[0x3C..0x40].copy_from_slice(&pe_off.to_le_bytes());

        // PE signature
        let p = pe_off as usize;
        buf[p..p + 4].copy_from_slice(b"PE\0\0");

        // COFF: machine x86_64, 1 section, opt size 112
        buf[p + 4..p + 6].copy_from_slice(&0x8664u16.to_le_bytes());
        buf[p + 6..p + 8].copy_from_slice(&1u16.to_le_bytes());
        buf[p + 20..p + 22].copy_from_slice(&160u16.to_le_bytes()); // SizeOfOptionalHeader (COFF offset 16)

        // Optional header PE32+ magic, 16 RVAs, subsystem GUI
        // opt_size = 160, so optional header spans [opt, opt+160)
        let opt = p + 24;
        buf[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes()); // PE32+
        // NumberOfRvaAndSizes at opt+108
        buf[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
        // Import directory entry at opt+128+1*8 = opt+136: RVA, Size
        let import_dir_rva = 0x1000u32;
        let import_dir_size = 0x34u32; // 2 descriptors (1 real + 1 null) = 40 bytes
        buf[opt + 136..opt + 140].copy_from_slice(&import_dir_rva.to_le_bytes());
        buf[opt + 140..opt + 144].copy_from_slice(&import_dir_size.to_le_bytes());
        // Subsystem at opt+68 = GUI (2)
        buf[opt + 68..opt + 70].copy_from_slice(&2u16.to_le_bytes());

        // Section table at p + 4 + 20 + opt_size = p + 184
        let sec_off = p + 184;
        // .text: VirtualAddress=0x1000, VirtualSize=0x5000, SizeOfRawData=0x5000, PointerToRawData=0x1000
        // With PointerToRawData == VirtualAddress, RVA maps 1:1 to file offset within the section.
        buf[sec_off..sec_off + 8].copy_from_slice(b".text\0\0\0"); // Name
        buf[sec_off + 8..sec_off + 12].copy_from_slice(&0x5000u32.to_le_bytes());   // VirtualSize
        buf[sec_off + 12..sec_off + 16].copy_from_slice(&0x1000u32.to_le_bytes());  // VirtualAddress
        buf[sec_off + 16..sec_off + 20].copy_from_slice(&0x5000u32.to_le_bytes());  // SizeOfRawData
        buf[sec_off + 20..sec_off + 24].copy_from_slice(&0x1000u32.to_le_bytes());  // PointerToRawData

        // Import descriptor 1 at file offset 0x1000 (RVA 0x1000 maps 1:1 to file offset 0x1000)
        let desc_off = import_dir_rva as usize; // 0x1000
        // OriginalFirstThunk=0x2000, Name=0x3000, FirstThunk=0x2000
        buf[desc_off..desc_off + 4].copy_from_slice(&0x2000u32.to_le_bytes());
        buf[desc_off + 12..desc_off + 16].copy_from_slice(&0x3000u32.to_le_bytes());
        buf[desc_off + 16..desc_off + 20].copy_from_slice(&0x2000u32.to_le_bytes());
        // Null terminator descriptor at desc_off + 20 (all zeros already)

        // DLL name "kernel32.dll\0" at RVA 0x3000 -> file offset 0x3000
        let dll_name = b"kernel32.dll\0";
        buf[0x3000..0x3000 + dll_name.len()].copy_from_slice(dll_name);

        // INT/IAT at RVA 0x2000 -> file offset 0x2000 (2 entries, PE32+ -> 8 bytes each)
        // Entry 1: import-by-name RVA 0x4000
        buf[0x2000..0x2008].copy_from_slice(&0x4000u64.to_le_bytes());
        // Entry 2: import-by-ordinal 42 -> flag + ordinal
        buf[0x2008..0x2010].copy_from_slice(&(0x8000_0000_0000_0000u64 | 42u64).to_le_bytes());
        // Entry 3: null terminator (already zeros)

        // Import-by-name at RVA 0x4000 -> file offset 0x4000: Hint(0) + "GetCurrentProcessId\0"
        let ibname = b"GetCurrentProcessId\0";
        buf[0x4000..0x4002].copy_from_slice(&0u16.to_le_bytes());
        buf[0x4002..0x4002 + ibname.len()].copy_from_slice(ibname);

        let mut path = std::env::temp_dir();
        path.push(format!("nova_test_pe_imports_{suffix}.exe"));
        std::fs::write(&path, &buf).unwrap();
        path
    }

    #[test]
    fn parses_pe_imports_real() {
        let path = write_pe_with_imports("real");
        let imports = parse_pe_imports(&path).unwrap();
        assert_eq!(imports.len(), 1);
        assert_eq!(imports[0].dll, "kernel32.dll");
        assert_eq!(imports[0].functions.len(), 2);
        assert_eq!(imports[0].functions[0].name.as_deref(), Some("GetCurrentProcessId"));
        assert_eq!(imports[0].functions[0].ordinal, None);
        assert_eq!(imports[0].functions[1].name, None);
        assert_eq!(imports[0].functions[1].ordinal, Some(42));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn parses_no_imports() {
        let path = write_pe_with_imports("noimports");
        // Overwrite import directory RVA to 0 to simulate no imports
        let mut buf = std::fs::read(&path).unwrap();
        let p = 256usize;
        let opt = p + 24;
        buf[opt + 136..opt + 140].copy_from_slice(&0u32.to_le_bytes());
        std::fs::write(&path, &buf).unwrap();
        let imports = parse_pe_imports(&path).unwrap();
        assert!(imports.is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rejects_non_pe() {
        let mut path = std::env::temp_dir();
        path.push("nova_test_not_pe.exe");
        std::fs::write(&path, b"not a pe").unwrap();
        let res = parse_pe_imports(&path);
        assert!(res.is_err());
        let _ = std::fs::remove_file(path);
    }
}
