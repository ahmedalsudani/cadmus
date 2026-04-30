use cadmus_core::anyhow::Error;
use cadmus_core::chrono::Utc;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

pub fn write_item(
    item: &feed_rs::model::Entry,
    feed_name: &str,
    output_dir: &Path,
) -> Result<PathBuf, Error> {
    let title = item.title.as_ref().map(|t| t.content.as_str()).unwrap_or("Untitled");
    let author = item
        .authors
        .first()
        .map(|a| a.name.as_str())
        .unwrap_or(feed_name);
    let published = item.published.as_ref().map(|d| d.to_rfc3339()).unwrap_or_else(|| Utc::now().to_rfc3339());

    let content = extract_content(item);
    let guid = item.id.as_str();

    let filename = sanitize_filename(title, 64);
    let mut filepath = output_dir.join(&filename);
    filepath.set_extension("epub");

    let mut counter = 1;
    let base_path = filepath.clone();
    while filepath.exists() {
        let stem = base_path.file_stem().unwrap().to_string_lossy();
        filepath = output_dir.join(format!("{}-{}", stem, counter));
        filepath.set_extension("epub");
        counter += 1;
    }

    let file = std::fs::File::create(&filepath)?;
    let mut zip = ZipWriter::new(file);

    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;

    zip.start_file("META-INF/container.xml", deflated)?;
    write_container_xml(&mut zip)?;

    zip.start_file("OEBPS/content.opf", deflated)?;
    write_content_opf(&mut zip, title, author, &published, guid)?;

    zip.start_file("OEBPS/toc.ncx", deflated)?;
    write_toc_ncx(&mut zip, title)?;

    zip.start_file("OEBPS/article.xhtml", deflated)?;
    write_article_xhtml(&mut zip, title, author, &content)?;

    zip.finish()?;

    Ok(filepath)
}

fn extract_content(item: &feed_rs::model::Entry) -> String {
    if let Some(content) = &item.content {
        content.body.clone().unwrap_or_default()
    } else if let Some(summary) = &item.summary {
        summary.content.clone()
    } else {
        String::new()
    }
}

fn sanitize_filename(name: &str, max_len: usize) -> String {
    name.chars()
        .take(max_len)
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn write_container_xml<W: Write + std::io::Seek>(zip: &mut ZipWriter<W>) -> Result<(), Error> {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;
    zip.write_all(xml.as_bytes())?;
    Ok(())
}

fn write_content_opf<W: Write + std::io::Seek>(
    zip: &mut ZipWriter<W>,
    title: &str,
    author: &str,
    published: &str,
    _guid: &str,
) -> Result<(), Error> {
    let uuid = Uuid::new_v4().to_string();
    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package version="2.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uuid_id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uuid_id">{}</dc:identifier>
    <dc:title>{}</dc:title>
    <dc:creator>{}</dc:creator>
    <dc:language>en</dc:language>
    <dc:date>{}</dc:date>
    <meta name="calibre:timestamp" content="{}"/>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="article" href="article.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="article"/>
  </spine>
  <guide>
    <reference type="toc" title="Table of Contents" href="toc.ncx"/>
    <reference type="text" title="Start" href="article.xhtml"/>
  </guide>
</package>"#,
        uuid, title, author, published, published
    );
    zip.write_all(opf.as_bytes())?;
    Ok(())
}

fn write_toc_ncx<W: Write + std::io::Seek>(zip: &mut ZipWriter<W>, title: &str) -> Result<(), Error> {
    let ncx = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx version="2005-1" xmlns="http://www.daisy.org/z3986/2005/ncx/">
  <head>
    <meta name="dtb:uid" content="urn:uuid:cadmus"/>
    <meta name="dtb:depth" content="1"/>
    <meta name="dtb:totalPageCount" content="0"/>
    <meta name="dtb:maxPageNumber" content="0"/>
  </head>
  <docTitle>
    <text>{}</text>
  </docTitle>
  <navMap>
    <navPoint id="navpoint1" playOrder="1">
      <navLabel>
        <text>Article</text>
      </navLabel>
      <content src="article.xhtml"/>
    </navPoint>
  </navMap>
</ncx>"#,
        title
    );
    zip.write_all(ncx.as_bytes())?;
    Ok(())
}

fn write_article_xhtml<W: Write + std::io::Seek>(
    zip: &mut ZipWriter<W>,
    title: &str,
    author: &str,
    content: &str,
) -> Result<(), Error> {
    let xhtml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
  <title>{}</title>
  <meta charset="utf-8"/>
</head>
<body>
  <h1>{}</h1>
  <p class="author">{}</p>
  <div class="content">
    {}
  </div>
</body>
</html>"#,
        title, title, author, content
    );
    zip.write_all(xhtml.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("Hello World", 20), "Hello World");
        assert_eq!(sanitize_filename("Hello/World", 20), "Hello-World");
        assert_eq!(sanitize_filename("Hello!@#$%", 20), "Hello-----");
        assert_eq!(sanitize_filename("VeryLongTitleThatExceedsTheLimit", 10), "VeryLongTi");
    }

    #[test]
    fn test_epub_generation_placeholder() {
        let tmp = std::env::temp_dir().join(format!("rss_fetcher_test_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();

        let result = write_item(&feed_rs::model::Entry::default(), "TestFeed", &tmp);
        assert!(result.is_ok());
        let path = result.unwrap();
        assert!(path.exists());
        assert_eq!(path.extension().and_then(|s| s.to_str()), Some("epub"));

        std::fs::remove_dir_all(&tmp).ok();
    }
}
