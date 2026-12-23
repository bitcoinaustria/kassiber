//! Offline research harness. Never opens a book or starts the product.
use base64::Engine;
use image::{GrayImage, ImageFormat, Luma};
use kassiber_verify::{decode_qr, prove, VERIFY_LINK};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::Path,
};

mod bundle;
mod receipt;
mod release;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn read(path: &Path, max: u64) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > max {
        return Err("expected a bounded regular file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err("file too large".into());
    }
    Ok(bytes)
}

fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut opts = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.create_new(true)
        .write(true)
        .open(path)?
        .write_all(bytes)?;
    Ok(())
}

fn png(payload: &str) -> Result<Vec<u8>> {
    let code = qr_code::QrCode::new(payload).map_err(|_| "QR encoding failed")?;
    let side = (code.width() as u32 + 8) * 10;
    let image = GrayImage::from_fn(side, side, |x, y| {
        let (i, j) = ((x / 10) as usize, (y / 10) as usize);
        let inside = 4..4 + code.width();
        let dark = inside.contains(&i)
            && inside.contains(&j)
            && code[(i - 4, j - 4)] == qr_code::Color::Dark;
        Luma([if dark { 0 } else { 255 }])
    });
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

fn decode(image: &str) -> Result<String> {
    let bytes = read(Path::new(image), 10 << 20)?;
    let reader = image::ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
    let (w, h) = reader.into_dimensions()?;
    if w > 4096 || h > 4096 || w * h > 4_194_304 {
        return Err("crop the image to the QR".into());
    }
    let pixels = image::load_from_memory_with_format(&bytes, ImageFormat::Png)?.into_luma8();
    Ok(decode_qr(w as usize, h as usize, &pixels)?)
}

fn verify(key: &str, image: &str, options: &[String]) -> Result<()> {
    let vk = read(Path::new(key), 2048)?;
    let verified = kassiber_verify::verify(&vk, &decode(image)?)?;
    let c = verified.claim();
    let mut bundle_match = false;
    let mut pdf_match = false;
    let mut release_dir = None;
    for pair in options.chunks(2) {
        match pair {
            [flag, path] if flag == "--pdf" && !pdf_match => {
                if !verified.matches_pdf(&read(Path::new(path), 32 << 20)?) {
                    return Err("PDF bytes differ".into());
                }
                pdf_match = true;
            }
            [flag, path] if flag == "--bundle" && !bundle_match => {
                let b = bundle::load(Path::new(path))?;
                if !verified.matches(&b.claim, &b.manifest, &b.gains) {
                    return Err("bundle mismatch".into());
                }
                bundle_match = true;
            }
            [flag, path] if flag == "--release" && release_dir.is_none() => {
                release_dir = Some(path)
            }
            _ => return Err("expected --pdf FILE, --bundle DIR or --release DIR".into()),
        }
    }
    if let Some(dir) = release_dir {
        let commit = release::check(Path::new(dir), &c.version)?;
        if !commit.starts_with(&c.revision) {
            return Err("report revision differs from signed release".into());
        }
        println!("Claimed version and short revision match the release.");
    } else {
        println!("Release evidence not checked.");
    }
    println!("Experimental proof key SHA-256 {:x}", Sha256::digest(vk));
    println!(
        "KZ 174 arithmetic verified for {}. EUR {}.{:02}.",
        c.year,
        c.total_cents / 100,
        c.total_cents % 100
    );
    println!("Claimed exporter v{} ({}).", c.version, c.revision);
    println!(
        "{}",
        if pdf_match {
            "PDF bytes match. Contents not interpreted."
        } else {
            "No PDF comparison."
        }
    );
    println!(
        "{}",
        if bundle_match {
            "Local CSV opening matches."
        } else {
            "No local CSV comparison."
        }
    );
    println!(
        "Installation, completeness, classification and accuracy of source data remain unverified."
    );
    Ok(())
}

const USAGE: &str = concat!(
    "usage: receipt EXPORT NEW.png [--country CODE] [--kind KIND] [--build VERSION COMMIT] [--offline] | ",
    "compare QR.png EXPORT | setup NEW_DIR | prove PARAMS CSV_DIR PDF NEW.png [--offline] | ",
    "verify TRUSTED_KEY QR.png [--pdf FILE] [--bundle CSV_DIR] [--release DIR] | ",
    "release DIR VERSION"
);

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, input, output, options @ ..] if cmd == "receipt" => {
            receipt::create(Path::new(input), Path::new(output), options)?
        }
        [cmd, image, input] if cmd == "compare" => {
            receipt::compare(&decode(image)?, Path::new(input))?
        }
        [cmd, dir] if cmd == "setup" => {
            fs::create_dir(dir)?;
            let (pk, vk) = prove::setup()?;
            save(&Path::new(dir).join("prove.params"), &pk)?;
            save(&Path::new(dir).join("verify.key"), &vk)?;
            println!(
                "Experimental setup only. Verification key SHA-256 {:x}",
                Sha256::digest(vk)
            );
        }
        [cmd, params, dir, pdf, output, options @ ..]
            if cmd == "prove" && (options.is_empty() || options == ["--offline"]) =>
        {
            let b = bundle::load(Path::new(dir))?;
            let proof = prove::create(
                &read(Path::new(params), 64 << 20)?,
                &b.claim,
                &b.manifest,
                &b.gains,
                &read(Path::new(pdf), 32 << 20)?,
            )?;
            let web_key = base64::engine::general_purpose::STANDARD.decode(
                include_str!("../../../crates/kassiber-verify/tests/data/test-key.txt").trim(),
            )?;
            let text = if options.is_empty() && kassiber_verify::verify(&web_key, &proof).is_ok() {
                format!("{VERIFY_LINK}{proof}")
            } else {
                println!("Offline code. Use a verifier with the matching trusted key.");
                proof
            };
            save(Path::new(output), &png(&text)?)?;
            println!("Experimental KZ 174 proof. QR discloses year, EUR total, claimed version and revision.");
        }
        [cmd, key, image, rest @ ..] if cmd == "verify" => verify(key, image, rest)?,
        [cmd, dir, version] if cmd == "release" => {
            release::check(Path::new(dir), version)?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("Cannot complete check: {e}");
        std::process::exit(1);
    }
}
