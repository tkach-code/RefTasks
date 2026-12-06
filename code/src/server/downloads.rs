use crate::shared::ArtifactContent;
use std::sync::{Arc, LazyLock};

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use jiff::ZonedDateTime;
use resvg::{tiny_skia, usvg};
use sqlx::{SqliteExecutor, SqlitePool};
use tower_sessions::Session;

use super::{AppState, auth, internal};
use crate::shared::drawing::{Shape, TEXT_FONT, scene_bounds, scene_svg};
use crate::shared::{AppError, ArtifactKind};

/// Space around the drawing in a downloaded PNG, in pixels.
pub const PNG_MARGIN: f64 = 24.0;
/// The size of an empty Drawing's PNG.
pub const EMPTY_PNG: (u32, u32) = (160, 120);
/// A PNG's longest side. Bigger drawings are scaled down to fit.
pub const PNG_MAX_SIDE: f64 = 4096.0;
/// The longest file name, before its extension.
const FILENAME_MAX: usize = 100;

/// The handwriting font text shapes are drawn with ([`TEXT_FONT`]), bundled so the PNG is
/// the same on every machine and served to browsers from the same bytes (SIL Open Font
/// License, see `assets/fonts/Caveat-OFL.txt`).
static TEXT_FONT_DATA: &[u8] = include_bytes!("../../assets/fonts/Caveat-Regular.ttf");

/// A fallback for anything Caveat has no glyph for (SIL Open Font License, see
/// `assets/fonts/OFL.txt`).
static FALLBACK_FONT: &[u8] = include_bytes!("../../assets/fonts/OpenSans-Regular.ttf");

static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_font_data(TEXT_FONT_DATA.to_vec());
    fonts.load_font_data(FALLBACK_FONT.to_vec());
    fonts.set_cursive_family(TEXT_FONT);
    fonts.set_sans_serif_family("Open Sans");
    Arc::new(fonts)
});

/// `GET /fonts/caveat.ttf`: the text font, for the whiteboard and the text box. Open to
/// anyone, since share pages use it.
pub async fn text_font_route() -> Response {
    (
        [
            (header::CONTENT_TYPE, "font/ttf"),
            (header::CACHE_CONTROL, "public, max-age=604800"),
        ],
        TEXT_FONT_DATA,
    )
        .into_response()
}

/// A file to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub filename: String,
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

/// An artifact as a file, as it was last saved, named with the time `at` as a prefix.
/// Any signed-in member may download. `NotFound` if it doesn't exist.
pub async fn download_artifact(
    pool: &SqlitePool,
    id: i64,
    at: &ZonedDateTime,
) -> Result<Download, AppError> {
    let mut file = artifact_file(pool, id).await?;
    file.filename = format!("{}{}", crate::server::clock::file_prefix(at), file.filename);
    Ok(file)
}

/// Run CPU-heavy work (rendering a PNG, building a zip) on Tokio's blocking threads, so
/// it never holds up the threads serving everyone's requests and live edits. A panic
/// in `work` becomes `Internal`, like any other failure.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| internal(format!("background work failed: {e}")))?
}

/// An artifact as a file, as it was last saved, named after the artifact.
/// `NotFound` if it doesn't exist. A Drawing's PNG is rendered off the async runtime.
pub async fn artifact_file(db: impl SqliteExecutor<'_>, id: i64) -> Result<Download, AppError> {
    let (kind, name, content): (String, String, Vec<u8>) =
        sqlx::query_as("SELECT kind, name, content FROM artifact WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(internal)?
            .ok_or(AppError::NotFound)?;
    let kind = super::rows::artifact_kind(id, &kind)?;
    blocking(move || file_of(id, kind, &name, &content)).await
}

/// The file for an artifact's stored content.
fn file_of(id: i64, kind: ArtifactKind, name: &str, content: &[u8]) -> Result<Download, AppError> {
    let damaged = |e| internal(format!("artifact {id}: {e}"));
    Ok(
        match ArtifactContent::read(kind, content).map_err(damaged)? {
            ArtifactContent::Document(text) => Download {
                filename: safe_filename(name, "md"),
                content_type: "text/markdown; charset=utf-8",
                bytes: text.into_bytes(),
            },
            ArtifactContent::Drawing(shapes) => Download {
                filename: safe_filename(name, "png"),
                content_type: "image/png",
                bytes: drawing_png(&shapes)?,
            },
        },
    )
}

/// The shapes as a PNG: drawn as on the board at 100%, cropped to what is drawn plus a
/// margin, on white. An empty drawing gives a small blank image.
pub fn drawing_png(shapes: &[Shape]) -> Result<Vec<u8>, AppError> {
    let blank = || {
        let mut pixmap = tiny_skia::Pixmap::new(EMPTY_PNG.0, EMPTY_PNG.1)
            .ok_or_else(|| internal("could not make an empty image"))?;
        pixmap.fill(tiny_skia::Color::WHITE);
        pixmap.encode_png().map_err(internal)
    };
    let Some(rough) = scene_bounds(shapes) else {
        return blank();
    };
    // The SVG spans a rough box; the real one (text glyphs, arrow heads) comes from usvg.
    let rough = rough.grow(PNG_MARGIN);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{x} {y} {w} {h}">{}</svg>"#,
        scene_svg(shapes),
        x = rough.min_x,
        y = rough.min_y,
        w = rough.width().max(1.0),
        h = rough.height().max(1.0),
    );
    let options = usvg::Options {
        font_family: "Open Sans".to_string(),
        fontdb: FONTS.clone(),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(&svg, &options).map_err(internal)?;
    let Some(drawn) = tree.root().abs_stroke_bounding_box() else {
        return blank();
    };
    let (width, height) = (
        f64::from(drawn.width()) + 2.0 * PNG_MARGIN,
        f64::from(drawn.height()) + 2.0 * PNG_MARGIN,
    );
    let scale = (PNG_MAX_SIDE / width.max(height)).min(1.0);
    let mut pixmap = tiny_skia::Pixmap::new(
        (width * scale).ceil().max(1.0) as u32,
        (height * scale).ceil().max(1.0) as u32,
    )
    .ok_or_else(|| internal("could not make the image"))?;
    pixmap.fill(tiny_skia::Color::WHITE);
    let shift = |edge: f32| (PNG_MARGIN - f64::from(edge)) as f32;
    let transform = tiny_skia::Transform::from_scale(scale as f32, scale as f32)
        .pre_translate(shift(drawn.left()), shift(drawn.top()));
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    pixmap.encode_png().map_err(internal)
}

/// A file name made from an artifact's name: characters that aren't allowed in file
/// names on common systems become `-`, spaces are collapsed, it is shortened, and it is
/// never empty or a reserved Windows name.
pub fn safe_filename(name: &str, extension: &str) -> String {
    format!("{}.{extension}", safe_stem(name, "artifact", FILENAME_MAX))
}

/// A name made safe for a file or folder name (see `safe_filename`), at most `max`
/// characters, and `fallback` when nothing is left.
pub fn safe_stem(name: &str, fallback: &str, max: usize) -> String {
    let replaced: String = name
        .chars()
        .map(|c| {
            if c.is_whitespace() {
                ' '
            } else if c.is_control()
                || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            {
                '-'
            } else {
                c
            }
        })
        .collect();
    let mut stem: String = replaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect();
    stem = stem
        .trim_matches(|c: char| c == '.' || c == ' ')
        .to_string();
    if stem.is_empty() {
        stem = fallback.to_string();
    }
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(&stem)) {
        stem.push('_');
    }
    stem
}

/// The `Content-Disposition` value for a file name: an ASCII fallback and the exact
/// name in UTF-8 (RFC 6266).
pub fn content_disposition(filename: &str) -> String {
    let ascii: String = filename
        .chars()
        .map(|c| {
            if (c.is_ascii_graphic() && c != '"' && c != '\\') || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for byte in filename.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

/// `GET /api/artifacts/{id}/download`, for any signed-in member. Saves the artifact's
/// open room first, so the file has the latest changes.
pub async fn download_route(
    Path(id): Path<i64>,
    session: Session,
    State(state): State<AppState>,
) -> Response {
    match auth::signed_in_member_id(&session).await {
        Ok(Some(_)) => {}
        Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    state.rooms.save_artifact(id).await;
    file_response(download_artifact(&state.pool, id, &crate::server::clock::now()).await)
}

/// A file as an attachment the browser saves, or the error's status.
pub fn file_response(file: Result<Download, AppError>) -> Response {
    match file {
        Ok(file) => (
            [
                (header::CONTENT_TYPE, file.content_type.to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    content_disposition(&file.filename),
                ),
                (header::CACHE_CONTROL, "no-store".to_string()),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            ],
            file.bytes,
        )
            .into_response(),
        Err(AppError::NotFound) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::artifacts::create_artifact;
    use crate::server::test_support::{test_member, test_pool, test_task};
    use crate::shared::artifact;
    use crate::shared::drawing::{ShapeKind, insert_shape, shapes_ref};
    use yrs::Transact;

    #[tokio::test]
    async fn failing_background_work_is_an_internal_error() {
        assert_eq!(blocking(|| Ok(7)).await, Ok(7));
        assert_eq!(
            blocking(|| Err::<(), _>(AppError::NotFound)).await,
            Err(AppError::NotFound)
        );
        let panicked: Result<(), AppError> = blocking(|| panic!("render blew up")).await;
        assert_eq!(panicked, Err(AppError::Internal));
    }

    async fn artifact_with(pool: &SqlitePool, kind: ArtifactKind, name: &str) -> i64 {
        let alice = test_member(pool, "alice").await;
        let task = test_task(pool, alice, &[alice]).await;
        create_artifact(pool, alice, task, kind, name)
            .await
            .unwrap()
    }

    async fn store(pool: &SqlitePool, id: i64, content: Vec<u8>) {
        sqlx::query("UPDATE artifact SET content = ? WHERE id = ?")
            .bind(content)
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
    }

    fn rect(id: &str, x: f64, y: f64, w: f64, h: f64) -> Shape {
        Shape {
            id: id.into(),
            kind: ShapeKind::Rectangle,
            x,
            y,
            points: vec![0.0, 0.0, w, h],
            color: "#e03131".into(),
            width: 4.0,
            z: 1.0,
            text: None,
        }
    }

    fn drawing_content(shapes: &[Shape]) -> Vec<u8> {
        let doc = artifact::load(&artifact::empty_drawing()).unwrap();
        let map = shapes_ref(&doc);
        {
            let mut txn = doc.transact_mut();
            for s in shapes {
                insert_shape(&map, &mut txn, s);
            }
        }
        artifact::encode(&doc)
    }

    /// A fixed download time, in a zone other than the test machine's.
    fn at() -> ZonedDateTime {
        "2026-12-05T09:07:03[Europe/Kyiv]".parse().unwrap()
    }

    fn decode(png: &[u8]) -> tiny_skia::Pixmap {
        tiny_skia::Pixmap::decode_png(png).expect("a valid PNG")
    }

    fn is_white(p: &tiny_skia::Pixmap, x: u32, y: u32) -> bool {
        let c = p.pixel(x, y).unwrap();
        (c.red(), c.green(), c.blue(), c.alpha()) == (255, 255, 255, 255)
    }

    #[tokio::test]
    async fn a_document_downloads_as_its_exact_markdown() {
        let pool = test_pool().await;
        let id = artifact_with(&pool, ArtifactKind::Document, "Release notes: v2/3").await;
        let text = "# Title\n\n- **bold** & <tags> \u{1F600}\r\nlast line without newline";
        store(
            &pool,
            id,
            artifact::set_document_text(&artifact::empty_document(), text).unwrap(),
        )
        .await;
        let file = download_artifact(&pool, id, &at()).await.unwrap();
        assert_eq!(file.bytes, text.as_bytes());
        assert_eq!(file.content_type, "text/markdown; charset=utf-8");
        assert_eq!(file.filename, "20261205-090703-Release notes- v2-3.md");
        assert_eq!(
            download_artifact(&pool, id + 100, &at()).await,
            Err(AppError::NotFound)
        );
    }

    #[tokio::test]
    async fn a_drawing_downloads_as_a_cropped_png_on_white() {
        let pool = test_pool().await;
        let id = artifact_with(&pool, ArtifactKind::Drawing, "Sketch").await;
        // Far from the origin: the image is cropped to the shapes, not to (0, 0).
        let shapes = [
            rect("a", 1000.0, 2000.0, 200.0, 100.0),
            rect("b", 1300.0, 2050.0, 100.0, 150.0),
        ];
        store(&pool, id, drawing_content(&shapes)).await;
        let file = download_artifact(&pool, id, &at()).await.unwrap();
        assert_eq!(file.filename, "20261205-090703-Sketch.png");
        assert_eq!(file.content_type, "image/png");
        let png = decode(&file.bytes);
        // The shapes span 400 by 200, plus half a stroke on each side, plus the margins,
        // give or take the pencil lines running a little past their corners.
        let (w, h) = (
            400.0 + 4.0 + 2.0 * PNG_MARGIN,
            200.0 + 4.0 + 2.0 * PNG_MARGIN,
        );
        assert!(
            (png.width() as f64 - w).abs() <= 16.0,
            "width {}",
            png.width()
        );
        assert!(
            (png.height() as f64 - h).abs() <= 16.0,
            "height {}",
            png.height()
        );
        assert!(is_white(&png, 0, 0), "the corner is white");
        assert!(is_white(&png, png.width() - 1, png.height() - 1));
        // The first rectangle's left edge sits about one margin in.
        let edge = PNG_MARGIN as u32;
        let red = (0..20).any(|dx| {
            let c = png.pixel(edge + dx, edge + 30).unwrap();
            c.red() > 180 && c.green() < 120
        });
        assert!(red, "a red stroke near the left edge");
        assert!(is_white(&png, edge + 50, edge + 50), "inside is not filled");
    }

    #[test]
    fn text_is_drawn_with_the_bundled_font() {
        let text = Shape {
            kind: ShapeKind::Text,
            text: Some("Hello".into()),
            color: "#1e1e1e".into(),
            ..rect("t", 0.0, 0.0, 0.0, 0.0)
        };
        let png = decode(&drawing_png(std::slice::from_ref(&text)).unwrap());
        let dark = png.pixels().iter().filter(|p| p.red() < 100).count();
        assert!(dark > 50, "the glyphs are drawn ({dark} dark pixels)");
        assert!(png.width() > 2 * PNG_MARGIN as u32 && png.height() > 2 * PNG_MARGIN as u32);
    }

    #[test]
    fn cyrillic_text_is_drawn_in_caveat_not_a_fallback() {
        let width = |family: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg"><text font-size="100" font-family="{family}">Привіт, світе</text></svg>"#
            );
            let options = usvg::Options {
                fontdb: FONTS.clone(),
                ..usvg::Options::default()
            };
            let tree = usvg::Tree::from_str(&svg, &options).unwrap();
            tree.root().abs_bounding_box().unwrap().width()
        };
        let (caveat, open_sans) = (width(&format!("{TEXT_FONT}, cursive")), width("Open Sans"));
        // Caveat is far narrower: had it lacked the letters, Open Sans would stand in.
        assert!(caveat < open_sans * 0.85, "{caveat} vs {open_sans}");
    }

    #[test]
    fn every_hand_drawn_kind_renders() {
        let with = |id: &str, kind, points: Vec<f64>| Shape {
            kind,
            points,
            ..rect(id, 0.0, 0.0, 0.0, 0.0)
        };
        for shape in [
            with(
                "s",
                ShapeKind::Stroke,
                vec![0.0, 0.0, 20.0, 5.0, 40.0, 30.0],
            ),
            with("d", ShapeKind::Stroke, vec![0.0, 0.0]),
            with("l", ShapeKind::Line, vec![0.0, 0.0, 60.0, 40.0]),
            with("a", ShapeKind::Arrow, vec![0.0, 0.0, 60.0, 40.0]),
            with("r", ShapeKind::Rectangle, vec![0.0, 0.0, 60.0, 40.0]),
            with("e", ShapeKind::Ellipse, vec![0.0, 0.0, 60.0, 40.0]),
        ] {
            let png = decode(&drawing_png(std::slice::from_ref(&shape)).unwrap());
            let inked = (0..png.width())
                .flat_map(|x| (0..png.height()).map(move |y| (x, y)))
                .any(|(x, y)| !is_white(&png, x, y));
            assert!(inked, "{:?} drew nothing", shape.kind);
        }
    }

    #[test]
    fn an_empty_drawing_is_a_small_blank_png() {
        let png = decode(&drawing_png(&[]).unwrap());
        assert_eq!((png.width(), png.height()), EMPTY_PNG);
        assert!(
            png.pixels()
                .iter()
                .all(|p| p.red() == 255 && p.alpha() == 255)
        );
    }

    #[test]
    fn a_huge_drawing_is_scaled_down() {
        let png = decode(&drawing_png(&[rect("r", 0.0, 0.0, 20_000.0, 100.0)]).unwrap());
        assert_eq!(png.width(), PNG_MAX_SIDE as u32);
        assert!(png.height() < 100);
    }

    #[test]
    fn the_prefix_is_the_download_time_in_its_own_zone() {
        assert_eq!(crate::server::clock::file_prefix(&at()), "20261205-090703-");
        // The same instant elsewhere: the prefix follows the zone (TZ on the server).
        let utc = at().with_time_zone(jiff::tz::TimeZone::UTC);
        assert_eq!(crate::server::clock::file_prefix(&utc), "20261205-070703-");
        let new_year: ZonedDateTime = "2026-12-31T23:59:59[Europe/Kyiv]".parse().unwrap();
        assert_eq!(
            crate::server::clock::file_prefix(&new_year),
            "20261231-235959-"
        );
    }

    #[test]
    fn filenames_are_safe() {
        assert_eq!(safe_filename("Plan", "md"), "Plan.md");
        assert_eq!(
            safe_filename("a/b\\c:d*e?f\"g<h>i|j", "md"),
            "a-b-c-d-e-f-g-h-i-j.md"
        );
        assert_eq!(
            safe_filename("  lots \t of\n space ", "md"),
            "lots of space.md"
        );
        assert_eq!(safe_filename("...", "png"), "artifact.png");
        assert_eq!(safe_filename("", "png"), "artifact.png");
        assert_eq!(safe_filename("con", "md"), "con_.md");
        assert_eq!(safe_filename("Ünïcödé 日本", "md"), "Ünïcödé 日本.md");
        assert_eq!(
            safe_filename(&"x".repeat(300), "md").len(),
            FILENAME_MAX + 3
        );
        assert_eq!(
            content_disposition("Ünï \"x\".md"),
            "attachment; filename=\"_n_ _x_.md\"; filename*=UTF-8''%C3%9Cn%C3%AF%20%22x%22.md"
        );
    }
}
