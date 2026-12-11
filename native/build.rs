use std::{env, fs, io, path::PathBuf, process::Command};

fn entry(output: &mut Vec<u8>, kind: u16, id: u16, lang: u16, bytes: &[u8]) {
    output.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    output.extend_from_slice(&32u32.to_le_bytes());
    for n in [0xffff, kind, 0xffff, id] {
        output.extend_from_slice(&n.to_le_bytes());
    }
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&0x1030u16.to_le_bytes());
    output.extend_from_slice(&lang.to_le_bytes());
    output.extend_from_slice(&[0; 8]);
    output.extend_from_slice(bytes);
    output.resize(output.len().next_multiple_of(4), 0);
}

fn icon_resources(ico: &[u8], output: &mut Vec<u8>) -> io::Result<()> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid LinkScope.ico");
    let header = ico.get(..6).ok_or_else(invalid)?;
    let count = usize::from(u16::from_le_bytes([header[4], header[5]]));
    let directory = ico.get(6..6 + count * 16).ok_or_else(invalid)?;
    let mut group = header.to_vec();
    for (index, item) in directory.chunks_exact(16).enumerate() {
        let id = index as u16 + 2;
        let size = u32::from_le_bytes(item[8..12].try_into().expect("icon size")) as usize;
        let offset = u32::from_le_bytes(item[12..16].try_into().expect("icon offset")) as usize;
        let image = ico
            .get(offset..offset.checked_add(size).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        entry(output, 3, id, 0, image);
        group.extend_from_slice(&item[..12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    entry(output, 14, 1, 0, &group);
    Ok(())
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=../LinkScope.ico");
    println!("cargo:rerun-if-changed=../LinkScope.manifest");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let target = env::var("TARGET").unwrap_or_default();
    if !target.contains("windows") {
        return Ok(());
    }
    let mut resources = Vec::new();
    entry(&mut resources, 0, 0, 0, &[]);
    icon_resources(include_bytes!("../LinkScope.ico"), &mut resources)?;
    let original = include_str!("../LinkScope.manifest");
    let identity = "<assemblyIdentity version=\"";
    let (before, rest) = original
        .split_once(identity)
        .expect("manifest assembly version");
    let (_, after) = rest
        .split_once('"')
        .expect("end of manifest assembly version");
    let manifest = format!("{before}{identity}{}.0\"{after}", env!("CARGO_PKG_VERSION"));
    entry(&mut resources, 24, 1, 0, manifest.as_bytes());
    let res = out.join("PeriLink.res");
    fs::write(&res, resources)?;
    if target.ends_with("msvc") {
        println!("cargo:rustc-link-arg-bin=PeriLink={}", res.display());
        return Ok(());
    }
    if let Some(windows) = env::var_os("WINDIR") {
        let cvtres =
            PathBuf::from(windows).join(r"Microsoft.NET\Framework64\v4.0.30319\cvtres.exe");
        let obj = out.join("PeriLink-resource.obj");
        let machine = if target.starts_with("x86_64") {
            "/MACHINE:X64"
        } else if target.starts_with("i686") {
            "/MACHINE:IX86"
        } else {
            "/MACHINE:ARM64"
        };
        if cvtres.is_file()
            && Command::new(cvtres)
                .arg("/NOLOGO")
                .arg(machine)
                .arg(format!("/OUT:{}", obj.display()))
                .arg(&res)
                .status()?
                .success()
        {
            println!("cargo:rustc-link-arg-bin=PeriLink={}", obj.display());
            return Ok(());
        }
    }
    println!("cargo:warning=Windows resource conversion is unavailable");
    Ok(())
}
