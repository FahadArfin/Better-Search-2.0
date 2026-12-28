use super::*;
use std::io::{Read, Seek};
use std::os::windows::fs::MetadataExt;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
type Cancel = Option<(Arc<AtomicUsize>, usize)>;
fn check(cancel: &Cancel) -> Result<()> {
    ensure!(
        !cancel
            .as_ref()
            .is_some_and(|(v, id)| v.load(Ordering::Relaxed) != *id),
        "Cancelled"
    );
    Ok(())
}
fn local(path: &Path) -> Result<fs::File> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_file() && m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) == 0,
        "Select a locally available regular file"
    );
    Ok(fs::File::open(path)?)
}
pub enum Content {
    Text(String),
    Video(Option<Box<Content>>),
    Picture {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        caption: String,
    },
}

pub fn preview(path: &Path) -> Result<Content> {
    let mut file = local(path)?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" | "mov" | "mkv" | "avi" | "webm" | "wmv" | "mpg" | "mpeg" | "mts"
        | "m2ts" => Ok(Content::Video(poster(path).ok().map(Box::new))),
        "jpg" | "jpeg" | "jfif" | "png" | "bmp" | "gif" | "webp" | "tif" | "tiff" | "heic"
        | "avif" | "pdf" => {
            ensure!(
                file.metadata()?.len() <= 128 * 1024 * 1024,
                "File exceeds the 128 MiB preview limit."
            );
            picture(path, ext == "pdf")
        }
        "docx" | "docm" => {
            ensure!(
                file.metadata()?.len() <= 16 * 1024 * 1024,
                "Word file exceeds the 16 MiB preview limit."
            );
            let mut zip = zip::ZipArchive::new(file)?;
            let part = zip.by_name("word/document.xml")?;
            let mut xml = Vec::new();
            part.take(2 * 1024 * 1024 + 1).read_to_end(&mut xml)?;
            ensure!(
                xml.len() <= 2 * 1024 * 1024,
                "Document text is too large to preview."
            );
            Ok(Content::Text(word_text(&xml)?))
        }
        _ => {
            let mut buf = Vec::new();
            (&mut file).take(65537).read_to_end(&mut buf)?;
            let more = buf.len() > 65536;
            buf.truncate(65536);
            let mut text = if buf.starts_with(&[255, 254]) || buf.starts_with(&[254, 255]) {
                String::from_utf16_lossy(
                    &buf[2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| {
                            if buf[0] == 255 {
                                u16::from_le_bytes([b[0], b[1]])
                            } else {
                                u16::from_be_bytes([b[0], b[1]])
                            }
                        })
                        .collect::<Vec<_>>(),
                )
            } else {
                let data = buf.strip_prefix(&[239, 187, 191]).unwrap_or(&buf);
                match std::str::from_utf8(data) {
                    Ok(text) => text.to_owned(),
                    Err(e) if more && e.error_len().is_none() => {
                        std::str::from_utf8(&data[..e.valid_up_to()])?.to_owned()
                    }
                    _ => anyhow::bail!("No readable preview for this file type."),
                }
            };
            ensure!(
                !text.contains('\0'),
                "No readable preview for this file type."
            );
            if more {
                text.push_str("\n\n… Preview limited to 64 KiB.");
            }
            if text.is_empty() {
                text.push_str("Empty file");
            }
            Ok(Content::Text(
                text.replace("\r\n", "\n").replace('\n', "\r\n"),
            ))
        }
    }
}

fn word_text(xml: &[u8]) -> Result<String> {
    use quick_xml::{Reader, events::Event};
    let mut reader = Reader::from_reader(xml);
    let mut out = String::new();
    let mut inside = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.local_name().as_ref() == b"t" => inside = true,
            Event::End(e) if e.local_name().as_ref() == b"t" => inside = false,
            Event::End(e) if e.local_name().as_ref() == b"p" => out.push_str("\r\n"),
            Event::Empty(e) if e.local_name().as_ref() == b"tab" => out.push('\t'),
            Event::Empty(e) if e.local_name().as_ref() == b"br" => out.push_str("\r\n"),
            Event::Text(e) if inside => out.push_str(&e.decode()?),
            Event::GeneralRef(e) if inside => {
                if let Some(ch) = e.resolve_char_ref()? {
                    out.push(ch);
                } else if let Some(ch) = quick_xml::escape::resolve_predefined_entity(&e.decode()?)
                {
                    out.push_str(ch);
                }
            }
            Event::Eof => break,
            _ => (),
        }
        if out.len() >= 65536 {
            out.push_str("\r\n… Preview truncated.");
            break;
        }
    }
    ensure!(!out.trim().is_empty(), "No readable text in this document.");
    Ok(out)
}

fn picture(path: &Path, pdf: bool) -> Result<Content> {
    use windows::{
        Data::Pdf::*,
        Graphics::Imaging::*,
        Storage::{StorageFile, Streams::InMemoryRandomAccessStream},
        core::HSTRING,
    };
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let (decoder, pages) = if pdf {
        let doc = PdfDocument::LoadFromFileAsync(&file)?.join()?;
        let page = doc.GetPage(0)?;
        let size = page.Size()?;
        ensure!(
            size.Width > 0. && size.Height > 0.,
            "Invalid PDF dimensions"
        );
        let ratio = 1200. / size.Width.max(size.Height);
        let options = PdfPageRenderOptions::new()?;
        options.SetDestinationWidth((size.Width * ratio).round().max(1.) as u32)?;
        options.SetDestinationHeight((size.Height * ratio).round().max(1.) as u32)?;
        let stream = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&stream, &options)?
            .join()?;
        page.Close()?;
        stream.Seek(0)?;
        (
            BitmapDecoder::CreateAsync(&stream)?.join()?,
            Some(doc.PageCount()?),
        )
    } else {
        let stream = file.OpenReadAsync()?.join()?;
        (BitmapDecoder::CreateAsync(&stream)?.join()?, None)
    };
    decode(decoder, pages)
}
fn poster(path: &Path) -> Result<Content> {
    use windows::{
        Graphics::Imaging::BitmapDecoder,
        Storage::{FileProperties::ThumbnailMode, StorageFile},
        core::HSTRING,
    };
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let thumb = file
        .GetThumbnailAsyncOverloadDefaultOptions(ThumbnailMode::VideosView, 512)?
        .join()?;
    decode(BitmapDecoder::CreateAsync(&thumb)?.join()?, None)
}
fn decode(
    decoder: windows::Graphics::Imaging::BitmapDecoder,
    pages: Option<u32>,
) -> Result<Content> {
    use windows::Graphics::Imaging::*;
    let (w, h) = (decoder.PixelWidth()?, decoder.PixelHeight()?);
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 64_000_000,
        "Image exceeds the 64 megapixel preview limit."
    );
    let ratio = (1200. / w.max(h) as f64).min(1.);
    let sw = (w as f64 * ratio).round().max(1.) as u32;
    let sh = (h as f64 * ratio).round().max(1.) as u32;
    let transform = BitmapTransform::new()?;
    transform.SetScaledWidth(sw)?;
    transform.SetScaledHeight(sh)?;
    let pixels = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &transform,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )?
        .join()?
        .DetachPixelData()?;
    let (ow, oh) = (
        decoder.OrientedPixelWidth()?,
        decoder.OrientedPixelHeight()?,
    );
    let (width, height) = if ow == w { (sw, sh) } else { (sh, sw) };
    ensure!(
        pixels.len() == width as usize * height as usize * 4,
        "Unexpected preview dimensions."
    );
    let caption = pages.map_or_else(|| format!("{ow} × {oh}"), |n| format!("Page 1 of {n}"));
    // Composite transparent pixels on a light checkerboard before GDI scaling.
    let mut pixels = pixels.to_vec();
    for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if pixel[3] != 255 {
            let background =
                if (i % width as usize / 16 + i / width as usize / 16).is_multiple_of(2) {
                    222u16
                } else {
                    248
                };
            let extra = (background * (255 - pixel[3] as u16) / 255) as u8;
            for channel in &mut pixel[..3] {
                *channel = channel.saturating_add(extra);
            }
            pixel[3] = 255;
        }
    }
    Ok(Content::Picture {
        width,
        height,
        pixels,
        caption,
    })
}

#[test]
fn word_paragraphs_and_entities() {
    let xml=br#"<w:document><w:p><w:t>A &amp; B</w:t><w:tab/><w:t>30</w:t></w:p><w:p><w:t>Next</w:t></w:p></w:document>"#;
    assert_eq!(word_text(xml).unwrap(), "A & B\t30\r\nNext\r\n");
}
fn equal(a: &mut fs::File, b: &mut fs::File, bytes: u64, cancel: &Cancel) -> Result<bool> {
    let mut x = [0u8; 32768];
    let mut y = [0u8; 32768];
    let mut left = bytes;
    a.rewind()?;
    while left > 0 {
        check(cancel)?;
        let n = left.min(x.len() as u64) as usize;
        a.read_exact(&mut x[..n])?;
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
        left -= n as u64;
    }
    Ok(a.metadata()?.len() == bytes && b.metadata()?.len() == bytes)
}
pub fn duplicates(db: &Path, source: &Path, offset: usize, cancel: Cancel) -> Result<Vec<Hit>> {
    let mut f = local(source)?;
    let size = f.metadata()?.len();
    ensure!(size > 0, "Empty files are excluded");
    let id = ntfs::info(&f)?;
    let c = reader(db)?;
    let mut hits = Vec::new();
    let mut skip = offset;
    let mut stmt=c.prepare("SELECT d.path||i.name,i.modified FROM items i JOIN dirs d ON d.id=i.parent WHERE i.size=? AND i.kind=0")?;
    let mut rows = stmt.query([size as i64])?;
    while let Some(r) = rows.next()? {
        check(&cancel)?;
        let path: String = r.get(0)?;
        let Ok(mut candidate) = local(Path::new(&path)) else {
            continue;
        };
        if source.components().next() == Path::new(&path).components().next()
            && ntfs::info(&candidate).ok() == Some(id)
        {
            continue;
        }
        if candidate.metadata()?.len() != size
            || !equal(&mut f, &mut candidate, size, &cancel).unwrap_or(false)
        {
            continue;
        }
        if skip != 0 {
            skip -= 1;
            continue;
        }
        hits.push(Hit {
            path,
            bytes: size as i64,
            modified: r.get(1)?,
            folder: false,
        });
        if hits.len() > PAGE {
            break;
        }
    }
    check(&cancel)?;
    Ok(hits)
}
/// A single insertion, deletion, substitution or adjacent transposition
/// anywhere in a substring. Long queries use two disjoint FTS anchors.
pub(super) fn near(text: &str, needle: &[char]) -> bool {
    let s = text.to_lowercase().chars().collect::<Vec<_>>();
    for i in 0..s.len() {
        let a = &s[i..];
        if a.len() + 1 < needle.len() {
            break;
        }
        let k = a.iter().zip(needle).take_while(|(x, y)| x == y).count();
        if k == needle.len() {
            return true;
        }
        let a = &a[k..];
        let b = &needle[k..];
        if a.starts_with(&b[1..])
            || (!a.is_empty() && (a[1..].starts_with(b) || a[1..].starts_with(&b[1..])))
            || (a.len() >= 2
                && b.len() >= 2
                && a[0] == b[1]
                && a[1] == b[0]
                && a[2..].starts_with(&b[2..]))
        {
            return true;
        }
    }
    false
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_preview_limits_and_encoding() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("text.txt");
        fs::write(&file, [255, 254, 65, 0, 66, 0])?;
        assert!(matches!(preview(&file)?,Content::Text(v) if v=="AB"));
        fs::write(&file, format!("{}é", "a".repeat(65535)))?;
        assert!(matches!(preview(&file)?,Content::Text(v) if v.ends_with("64 KiB.")));
        fs::write(&file, [0, 0, 1, 2])?;
        assert!(preview(&file).is_err());
        Ok(())
    }
    #[test]
    fn inspect_library() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("work");
        fs::create_dir(&root)?;
        let db = tmp.path().join("db");
        let a = root.join("workspace.txt");
        fs::write(&a, "example")?;
        fs::write(root.join("copy"), "example")?;
        fs::write(root.join("other"), "examplX")?;
        let skip = root.join("skip");
        fs::create_dir(&skip)?;
        fs::write(skip.join("secret"), "example")?;
        toggle(&db, "exclude", skip.to_str().unwrap())?;
        build(&db, &[root], |_| true)?;
        assert_eq!(duplicates(&db, &a, 0, None)?.len(), 1);
        assert!(matches!(preview(&a)?,Content::Text(v) if v=="example"));
        assert!(search(&db, "secret", 0)?.is_empty());
        for q in ["~workspcae", "~workpace", "~workxspace", "~warkspace"] {
            assert_eq!(search(&db, q, 0)?.len(), 1, "{q}");
        }
        assert!(search(&db, "~warkspxce", 0)?.is_empty());
        assert!(toggle(&db, "saved", "type:code")?);
        assert!(!toggle(&db, "saved", "type:code")?);
        Ok(())
    }
}
