//! Rewrite a .lys through the archive writer so its headers are in canonical form (mode 0644,
//! uid/gid 0, empty names). Usage: canonicalise <file.lys>
use lythos_archive::Archive;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: canonicalise <file.lys>")?;
    let (a, report) = Archive::open(std::path::Path::new(&path))?;
    eprintln!("{} members, {} skipped", a.len(), report.skipped.len());
    a.save(std::path::Path::new(&path), 0)?;
    Ok(())
}
