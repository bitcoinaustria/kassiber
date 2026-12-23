//! Detached comparison codes for arbitrary final bytes. Never parse archives,
//! follow links or infer a country, build or tax status from a filename.
use super::*;
use kassiber_verify::export::ExportCheck;
use rand_core::{OsRng, RngCore};

pub fn create(input: &Path, output: &Path, mut options: &[String]) -> Result<()> {
    let (mut country, mut kind, mut version, mut commit) = ("", "", "", "");
    let mut offline = false;
    while !options.is_empty() {
        options = match options {
            [flag, tail @ ..] if flag == "--offline" && !offline => {
                offline = true;
                tail
            }
            [flag, v, tail @ ..] if flag == "--country" && country.is_empty() => {
                country = v;
                tail
            }
            [flag, v, tail @ ..] if flag == "--kind" && kind.is_empty() => {
                kind = v;
                tail
            }
            [flag, v, c, tail @ ..] if flag == "--build" && version.is_empty() => {
                version = v;
                commit = c;
                tail
            }
            _ => return Err(USAGE.into()),
        };
    }
    let folder = fs::symlink_metadata(input)?.is_dir();
    if folder {
        let parent = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if parent.canonicalize()?.starts_with(input.canonicalize()?) {
            return Err("save the QR outside the export directory".into());
        }
    }
    let mut nonce = [0u8; 16];
    OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| "randomness unavailable")?;
    let labels = format!("{country}|{kind}|{version}|{commit}");
    let mut check = ExportCheck::create(folder, &nonce, &labels)?;
    ingest(input, "", &mut check, 0)?;
    let data = check.finish()?;
    let text = if offline {
        data
    } else {
        format!("{VERIFY_LINK}{data}")
    };
    save(output, &png(&text)?)?;
    println!(
        "Unsigned file check created. Any supplied labels are public. No tax or origin proof."
    );
    Ok(())
}

pub fn compare(text: &str, input: &Path) -> Result<()> {
    if text
        .strip_prefix(VERIFY_LINK)
        .unwrap_or(text)
        .starts_with("KPDF1.")
    {
        if !fs::symlink_metadata(input)?.is_file() {
            return Err("expected a PDF file".into());
        }
        kassiber_verify::pdf::compare_pdf(text, &read(input, 128 << 20)?)?;
        println!("PDF matches the code. Origin and calculations remain unverified.");
        return Ok(());
    }
    let mut check = ExportCheck::parse(text)?;
    if check.folder() != fs::symlink_metadata(input)?.is_dir() {
        return Err("wrong export type".into());
    }
    ingest(input, "", &mut check, 0)?;
    check.finish()?;
    println!("Export matches the QR. Origin, readiness and calculations remain unverified.");
    Ok(())
}

fn ingest(input: &Path, name: &str, check: &mut ExportCheck, depth: usize) -> Result<()> {
    let meta = fs::symlink_metadata(input)?;
    if meta.is_file() {
        let mut file = File::open(input)?;
        let mut buffer = vec![0u8; 65536];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            check.update(&buffer[..count]);
        }
        check.end_file(name)?;
    } else if meta.is_dir() && depth < 64 {
        for entry in fs::read_dir(input)? {
            let entry = entry?;
            let component = entry
                .file_name()
                .into_string()
                .map_err(|_| "expected UTF-8 filenames")?;
            let path = if name.is_empty() {
                component
            } else {
                format!("{name}/{component}")
            };
            ingest(&entry.path(), &path, check, depth + 1)?;
        }
    } else {
        return Err("links, special files and deeply nested directories are unsupported".into());
    }
    Ok(())
}
