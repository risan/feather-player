//! Draws the window's own parts with Direct2D, over the picture or instead of one.

use std::path::PathBuf;
use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::core::{Interface, PCWSTR, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::layout::{self, Kind, Layout, MenuKind, Part, Rect, Row, SPEEDS, Situation};
use crate::media::Tags;
use crate::playlist;
use crate::subtitle::Text;
use crate::video::Gpu;

/// The files of the list and the name of where they are.
#[derive(Clone, Default)]
pub struct Files {
    pub folder: String,
    pub paths: Arc<Vec<PathBuf>>,
}

/// What the window wants to be seen, besides what the player knows.
#[derive(Clone, Default)]
pub struct View {
    /// The file's name. Empty without a file.
    pub name: String,
    pub full_screen: bool,
    pub maximized: bool,
    pub files: Files,
    pub current: usize,
    pub list: bool,
    pub scroll: f32,
    pub list_hover: Option<usize>,
    pub list_focus: Option<usize>,
    /// Whether the controls of a video are wanted. Everything else always shows its own.
    pub shown: bool,
    /// Controls fade, unless Windows has animations turned off.
    pub fade: bool,
    pub hover: Option<Part>,
    pub pressed: Option<Part>,
    pub focus: Option<Part>,
    /// Where the mouse is, across the window.
    pub pointer: f32,
    /// Where the seek bar is being dragged to.
    pub drag: Option<f64>,
    /// The menu that is open, and its highlighted choice.
    pub menu: Option<(MenuKind, usize)>,
    /// The rows of the tracks menu, and how far it is scrolled.
    pub rows: Arc<Vec<Row>>,
    pub menu_scroll: f32,
    /// The recent files of the empty window: their names and times.
    pub recent: Arc<Vec<(String, String)>>,
    pub tooltip: Option<Part>,
    /// Says what a key did, while the controls do not.
    pub label: Option<String>,
    pub time_left: bool,
    pub volume: f32,
    pub muted: bool,
    pub speed: f64,
    /// The words of the update button, and whether it can be pressed.
    pub update: Option<(String, bool)>,
}

/// What the player knows at the moment of drawing.
#[derive(Clone, Default)]
pub struct Playback {
    pub kind: Kind,
    pub duration: Option<f64>,
    pub position: f64,
    /// Play starts it: it is paused or at its end.
    pub stopped: bool,
    /// The file cannot be played.
    pub failed: bool,
    pub message: String,
    pub tags: Arc<Tags>,
    pub cover: Option<Arc<Vec<u8>>>,
    /// The subtitles of this moment.
    pub said: Vec<Arc<Text>>,
    /// There are sound or subtitle tracks to choose from.
    pub tracks: bool,
}

/// What a drawing put on the screen, in words, for `scripts/drive.ps1` to check.
#[derive(Clone, Default)]
pub struct Report {
    pub tooltip: Option<Part>,
    pub subtitle: String,
    /// Where the subtitle went.
    pub subtitle_box: Rect,
    /// Where the picture under it is.
    pub picture: Rect,
    pub menu: String,
    pub recent: String,
    pub label: String,
    pub update: String,
}

const fn colour(rgba: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (rgba >> 24) as f32 / 255.0,
        g: (rgba >> 16 & 0xff) as f32 / 255.0,
        b: (rgba >> 8 & 0xff) as f32 / 255.0,
        a: (rgba & 0xff) as f32 / 255.0,
    }
}

const BACKGROUND: D2D1_COLOR_F = colour(0x121110ff);
const PANEL: D2D1_COLOR_F = colour(0x1a1917ff);
const POPUP: D2D1_COLOR_F = colour(0x1f1d1bf5);
const TEXT: D2D1_COLOR_F = colour(0xf0ede8ff);
const TITLE: D2D1_COLOR_F = colour(0xd8d4ccff);
const WHITE: D2D1_COLOR_F = colour(0xffffffff);
const DIM: D2D1_COLOR_F = colour(0xa19b92ff);
const ACCENT: D2D1_COLOR_F = colour(0xe9a44cff);
const ACCENT_HOVER: D2D1_COLOR_F = colour(0xf2b766ff);
/// Text on the accent colour.
const ACCENT_INK: D2D1_COLOR_F = colour(0x1b1206ff);
const LINE: D2D1_COLOR_F = colour(0xffffff14);

fn area(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Middle,
}

struct Formats {
    body: IDWriteTextFormat,
    small: IDWriteTextFormat,
    heading: IDWriteTextFormat,
    button: IDWriteTextFormat,
    key: IDWriteTextFormat,
    title: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    large_icon: IDWriteTextFormat,
    small_icon: IDWriteTextFormat,
    note: IDWriteTextFormat,
    section: IDWriteTextFormat,
}

/// The subtitle as it was last laid out.
struct Said {
    text: String,
    italic: Vec<(u32, u32)>,
    size: f32,
    width: f32,
    layout: IDWriteTextLayout,
    metrics: DWRITE_TEXT_METRICS,
}

/// The glyphs of the icon font. Windows 10 has the older font, without some of the filled ones.
struct Glyphs {
    play: &'static str,
    pause: &'static str,
    previous: &'static str,
    next: &'static str,
}

const FLUENT: Glyphs = Glyphs {
    play: "\u{f5b0}",
    pause: "\u{f8ae}",
    previous: "\u{f8ac}",
    next: "\u{f8ad}",
};
const MDL2: Glyphs = Glyphs {
    play: "\u{f5b0}",
    pause: "\u{e769}",
    previous: "\u{e892}",
    next: "\u{e893}",
};

fn has_family(fonts: &IDWriteFactory, name: PCWSTR) -> bool {
    let mut collection = None;
    let mut index = 0;
    let mut exists = Default::default();

    // SAFETY: the pointers are writable and the name is a static string.
    unsafe {
        fonts
            .GetSystemFontCollection(&mut collection, false)
            .and_then(|()| match &collection {
                Some(collection) => collection.FindFamilyName(name, &mut index, &mut exists),
                None => Ok(()),
            })
            .is_ok()
            && exists.as_bool()
    }
}

fn format(
    fonts: &IDWriteFactory,
    family: PCWSTR,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat> {
    // SAFETY: plain creation calls with valid arguments.
    unsafe {
        let format = fonts.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let trimming = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            ..Default::default()
        };
        format.SetTrimming(&trimming, &fonts.CreateEllipsisTrimmingSign(&format)?)?;

        Ok(format)
    }
}

/// A darkening from the top or the bottom of the picture, behind the controls.
fn shade(context: &ID2D1DeviceContext, stops: &[(f32, u32)]) -> Result<ID2D1LinearGradientBrush> {
    let stops: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|(position, rgba)| D2D1_GRADIENT_STOP {
            position: *position,
            color: colour(*rgba),
        })
        .collect();

    // SAFETY: the stops are a complete list, and the collection lives as long as the brush.
    unsafe {
        let stops = context.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT,
        )?;
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default();

        context.CreateLinearGradientBrush(
            &line,
            None,
            &stops.cast::<ID2D1GradientStopCollection>()?,
        )
    }
}

pub struct Painter {
    context: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    fonts: IDWriteFactory,
    formats: Formats,
    glyphs: Glyphs,
    top_shade: ID2D1LinearGradientBrush,
    bottom_shade: ID2D1LinearGradientBrush,
    /// The cover's pixels and the brush that draws them.
    cover: Option<(Arc<Vec<u8>>, ID2D1BitmapBrush1)>,
    said: Option<Said>,
    target: Option<ID2D1Bitmap1>,
}

impl Painter {
    pub fn new(gpu: &Gpu) -> Result<Painter> {
        // SAFETY: plain creation calls with valid arguments. The objects keep their parents alive.
        let (context, brush, fonts) = unsafe {
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let device = factory.CreateDevice(&gpu.device.cast::<IDXGIDevice>()?)?;
            let context = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let brush = context.CreateSolidColorBrush(&TEXT, None)?;
            let fonts: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            (context, brush, fonts)
        };
        let text = match has_family(&fonts, w!("Segoe UI Variable Text")) {
            true => w!("Segoe UI Variable Text"),
            false => w!("Segoe UI"),
        };
        let (icons, glyphs) = match has_family(&fonts, w!("Segoe Fluent Icons")) {
            true => (w!("Segoe Fluent Icons"), FLUENT),
            false => (w!("Segoe MDL2 Assets"), MDL2),
        };
        let regular = DWRITE_FONT_WEIGHT_NORMAL;
        let bold = DWRITE_FONT_WEIGHT_SEMI_BOLD;
        let formats = Formats {
            body: format(&fonts, text, 13.0, regular)?,
            small: format(&fonts, text, 12.0, regular)?,
            heading: format(&fonts, text, 12.0, bold)?,
            button: format(&fonts, text, 13.0, bold)?,
            key: format(&fonts, text, 11.0, regular)?,
            title: format(&fonts, text, 21.0, bold)?,
            icon: format(&fonts, icons, 16.0, regular)?,
            large_icon: format(&fonts, icons, 19.0, regular)?,
            small_icon: format(&fonts, icons, 10.0, regular)?,
            note: format(&fonts, icons, 40.0, regular)?,
            section: format(&fonts, text, 11.0, bold)?,
        };
        let top_shade = shade(
            &context,
            &[
                (0.0, 0x000000dd),
                (0.45, 0x000000aa),
                (0.78, 0x00000044),
                (1.0, 0x00000000),
            ],
        )?;
        let bottom_shade = shade(
            &context,
            &[(0.0, 0x00000000), (0.55, 0x000000cc), (1.0, 0x000000cc)],
        )?;

        Ok(Painter {
            context,
            brush,
            fonts,
            formats,
            glyphs,
            top_shade,
            bottom_shade,
            cover: None,
            said: None,
            target: None,
        })
    }

    /// Releases the hold on the back buffer, which a resize needs.
    pub fn release_target(&mut self) {
        self.target = None;
    }

    /// Draws over `back_buffer`. `controls` is how solid the controls of a video are, from 0 to 1,
    /// and `picture` where a picture is under them.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        back_buffer: &ID3D11Texture2D,
        dpi: f32,
        view: &View,
        playback: &Playback,
        layout: &Layout,
        controls: f32,
        picture: Option<Rect>,
    ) -> Result<Report> {
        // SAFETY: the bitmap wraps the back buffer until `release_target`, and every draw happens
        // between BeginDraw and EndDraw.
        unsafe {
            if self.target.is_none() {
                let properties = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                };
                let surface: IDXGISurface = back_buffer.cast()?;
                self.target = Some(
                    self.context
                        .CreateBitmapFromDxgiSurface(&surface, Some(&properties))?,
                );
            }

            self.context.SetTarget(self.target.as_ref().unwrap());
            self.context.SetDpi(dpi, dpi);
            self.context.BeginDraw();

            if picture.is_none() {
                let black = matches!(playback.kind, Kind::Video | Kind::Opening);
                let background = if black {
                    colour(0x000000ff)
                } else {
                    BACKGROUND
                };
                self.context.Clear(Some(&background));
            }
        }

        let mut report = Report {
            picture: picture.unwrap_or_default(),
            ..Report::default()
        };
        let result = self.parts(view, playback, layout, controls, picture, &mut report);

        // SAFETY: ends the drawing begun above.
        unsafe {
            let ended = self.context.EndDraw(None, None);
            self.context.SetTarget(None);

            ended.and(result).map(|()| report)
        }
    }

    fn parts(
        &mut self,
        view: &View,
        playback: &Playback,
        layout: &Layout,
        controls: f32,
        picture: Option<Rect>,
        report: &mut Report,
    ) -> Result<()> {
        let video = playback.kind == Kind::Video;
        let opacity = if video { controls } else { 1.0 };

        match playback.kind {
            Kind::Empty => self.empty(view, layout, report)?,
            Kind::Music => self.music(view, playback, layout)?,
            Kind::Video | Kind::Opening => {}
        }

        self.title_bar(view, layout, opacity, report);

        if opacity > 0.0 && video {
            let stage = layout.stage;
            let top = Rect {
                top: (stage.bottom - 104.0).max(stage.top),
                ..stage
            };
            self.gradient(&self.bottom_shade.clone(), top, opacity);
        }

        // The message of a damaged file has its own place above the bottom.
        let message_top = layout.stage.bottom - if opacity > 0.0 { 96.0 } else { 40.0 };

        if let Some(picture) = picture
            && !playback.said.is_empty()
        {
            let lowest = (!playback.message.is_empty()).then_some(message_top - 4.0);
            self.subtitles(&playback.said, picture, layout, opacity, lowest, report)?;
        }

        // Under the controls and the messages, which must be read over it.
        if let Some(list) = layout.list {
            self.list(view, list);
        }

        if opacity > 0.0 {
            self.controls(view, playback, layout, opacity)?;
        }

        if video && !playback.message.is_empty() {
            let middle = (layout.stage.left + layout.stage.right) / 2.0;
            let width = self.width(&playback.message, &self.formats.body)? + 20.0;
            let pill = Rect::new(middle - width / 2.0, message_top, width, 24.0);
            self.round(pill, 4.0, colour(0x000000cc));
            self.text(
                &playback.message,
                &self.formats.body,
                pill,
                TEXT,
                Align::Middle,
            );
        }

        if let Some(label) = &view.label {
            let width = self.width(label, &self.formats.body)? + 20.0;
            let pill = Rect::new(12.0, layout.title.bottom + 8.0, width, 26.0);
            self.round(pill, 4.0, colour(0x000000cc));
            self.text(label, &self.formats.body, pill, WHITE, Align::Middle);
            report.label.clone_from(label);
        }

        if opacity <= 0.0 {
            return Ok(());
        }

        match view.menu {
            Some((MenuKind::Speed, highlighted)) => {
                if let Some(button) = layout.part(Part::Speed) {
                    self.menu(view, layout, button, highlighted);
                }
            }
            Some((MenuKind::Tracks, highlighted)) => {
                if let Some(button) = layout.part(Part::Tracks) {
                    self.tracks(view, layout, button, highlighted, report)?;
                }
            }
            None => {}
        }

        report.tooltip = self.tooltip(view, playback, layout)?;

        Ok(())
    }

    /// The layout of the subtitles, kept while they stay the same.
    fn lay_out(&mut self, said: &[Arc<Text>], size: f32, width: f32) -> Result<&Said> {
        let mut text = String::new();
        let mut italic = Vec::new();

        for one in said {
            if !text.is_empty() {
                text.push('\n');
            }

            let before = text.encode_utf16().count() as u32;
            italic.extend(
                one.italic
                    .iter()
                    .map(|range| (before + range.start, range.end - range.start)),
            );
            text += &one.text;
        }

        let same = self.said.as_ref().is_some_and(|said| {
            said.text == text && said.italic == italic && said.size == size && said.width == width
        });

        if !same {
            let units: Vec<u16> = text.encode_utf16().collect();
            let mut metrics = DWRITE_TEXT_METRICS::default();

            // SAFETY: the layout copies the text, and `metrics` is writable.
            let layout = unsafe {
                let format = self.fonts.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-us"),
                )?;
                format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                let layout = self
                    .fonts
                    .CreateTextLayout(&units, &format, width, 10_000.0)?;

                for (start, length) in &italic {
                    let range = DWRITE_TEXT_RANGE {
                        startPosition: *start,
                        length: *length,
                    };
                    layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
                }

                layout.GetMetrics(&mut metrics)?;

                layout
            };
            self.said = Some(Said {
                text,
                italic,
                size,
                width,
                layout,
                metrics,
            });
        }

        Ok(self.said.as_ref().unwrap())
    }

    /// The subtitles, centred near the bottom of the picture, and above the controls while these
    /// show. `lowest` is where something else starts below them.
    fn subtitles(
        &mut self,
        said: &[Arc<Text>],
        picture: Rect,
        layout: &Layout,
        controls: f32,
        lowest: Option<f32>,
        report: &mut Report,
    ) -> Result<()> {
        let size = (picture.height() * 0.045).max(16.0);
        let width = picture.width() * 0.8;
        let outline = (size * 0.07).clamp(1.0, 4.0);
        let plain = picture.bottom - (picture.height() * 0.04).max(8.0);
        let lifted = plain.min(layout.stage.bottom - layout::BAR_HEIGHT - 20.0);
        let bottom = plain + (lifted - plain) * controls;
        let bottom = lowest.map_or(bottom, |lowest| bottom.min(lowest));
        let brush = self.brush.clone();
        let context = self.context.clone();
        let left = (picture.left + picture.right - width) / 2.0;
        let said = self.lay_out(said, size, width)?;
        let height = said.metrics.height;
        let top = (bottom - height).max(layout.stage.top);
        report.subtitle.clone_from(&said.text);
        report.subtitle_box = Rect::new(
            left + said.metrics.left,
            top,
            said.metrics.widthIncludingTrailingWhitespace,
            height,
        );
        let draw = |across: f32, down: f32, colour: D2D1_COLOR_F| {
            let origin = Vector2 {
                x: left + across,
                y: top + down,
            };

            // SAFETY: between BeginDraw and EndDraw, and the brush and the layout are live.
            unsafe {
                brush.SetColor(&colour);
                context.DrawTextLayout(origin, &said.layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        };

        // SAFETY: sets how this context draws text, and is set back below.
        unsafe { context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE) };
        // A soft shadow below, then a dark outline all round, then the letters.
        draw(0.0, outline * 2.0, colour(0x00000066));

        for step in 0..16 {
            let angle = step as f32 * std::f32::consts::TAU / 16.0;
            draw(
                outline * angle.cos(),
                outline * angle.sin(),
                colour(0x000000e0),
            );
        }

        draw(0.0, 0.0, WHITE);
        // SAFETY: see above.
        unsafe { context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_DEFAULT) };

        Ok(())
    }

    fn tracks(
        &self,
        view: &View,
        layout: &Layout,
        button: Rect,
        highlighted: usize,
        report: &mut Report,
    ) -> Result<()> {
        let rows = &view.rows;
        let menu = layout::tracks_menu(button, layout.stage.bottom, rows);
        let shown = layout::tracks_view(menu);
        self.popup(menu, 7.0);

        // SAFETY: popped below, within the same drawing.
        unsafe {
            self.context
                .PushAxisAlignedClip(&area(shown), D2D1_ANTIALIAS_MODE_ALIASED);
        }

        for (index, row) in rows.iter().enumerate() {
            let place = layout::tracks_row(menu, rows, index, view.menu_scroll);
            let seen = place.bottom > shown.top && place.top < shown.bottom;
            let inner = Rect {
                left: place.left + 9.0,
                right: place.right - 9.0,
                ..place
            };

            match row {
                Row::Separator => {
                    let line =
                        Rect::new(place.left + 4.0, place.top + 5.0, place.width() - 8.0, 1.0);
                    self.fill(line, colour(0xffffff1c));
                }
                Row::Heading(name) => {
                    self.text(name, &self.formats.section, inner, DIM, Align::Left);

                    if seen {
                        report.menu += &format!("{name}\n");
                    }
                }
                Row::Item {
                    text, on, enabled, ..
                } => {
                    if index == highlighted && *enabled {
                        self.round(place, 4.0, colour_of_hover(0x14));
                    }

                    let mut name = Rect {
                        right: place.right - 24.0,
                        ..inner
                    };
                    let mut mark = "";

                    if !*enabled {
                        let note = "not supported";
                        let width = self.width(note, &self.formats.small)?;
                        let right = Rect {
                            left: inner.right - width,
                            ..inner
                        };
                        self.text(note, &self.formats.small, right, DIM, Align::Left);
                        name.right = right.left - 8.0;
                        mark = " (not supported)";
                    }

                    let ink = if *enabled { TEXT } else { colour(0xffffff59) };
                    self.text(text, &self.formats.body, name, ink, Align::Left);

                    if *on {
                        let check = Rect {
                            left: place.right - 24.0,
                            ..place
                        };
                        self.text(
                            "\u{e73e}",
                            &self.formats.small_icon,
                            check,
                            ACCENT,
                            Align::Middle,
                        );
                        mark = " *";
                    }

                    if seen {
                        report.menu += &format!("{text}{mark}\n");
                    }
                }
            }
        }

        // SAFETY: pushed above.
        unsafe { self.context.PopAxisAlignedClip() };

        Ok(())
    }

    fn fill(&self, rect: Rect, colour: D2D1_COLOR_F) {
        // SAFETY: between BeginDraw and EndDraw, as for every call of this kind below.
        unsafe {
            self.brush.SetColor(&colour);
            self.context.FillRectangle(&area(rect), &self.brush);
        }
    }

    fn round(&self, rect: Rect, radius: f32, colour: D2D1_COLOR_F) {
        let shape = D2D1_ROUNDED_RECT {
            rect: area(rect),
            radiusX: radius,
            radiusY: radius,
        };

        // SAFETY: see `fill`.
        unsafe {
            self.brush.SetColor(&colour);
            self.context.FillRoundedRectangle(&shape, &self.brush);
        }
    }

    fn outline(&self, rect: Rect, radius: f32, colour: D2D1_COLOR_F, width: f32) {
        let half = width / 2.0;
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left + half,
                top: rect.top + half,
                right: rect.right - half,
                bottom: rect.bottom - half,
            },
            radiusX: radius,
            radiusY: radius,
        };

        // SAFETY: see `fill`.
        unsafe {
            self.brush.SetColor(&colour);
            self.context
                .DrawRoundedRectangle(&shape, &self.brush, width, None);
        }
    }

    fn dot(&self, x: f32, y: f32, radius: f32, colour: D2D1_COLOR_F) {
        let shape = D2D1_ELLIPSE {
            point: Vector2 { x, y },
            radiusX: radius,
            radiusY: radius,
        };

        // SAFETY: see `fill`.
        unsafe {
            self.brush.SetColor(&colour);
            self.context.FillEllipse(&shape, &self.brush);
        }
    }

    fn gradient(&self, brush: &ID2D1LinearGradientBrush, rect: Rect, opacity: f32) {
        // SAFETY: see `fill`.
        unsafe {
            brush.SetStartPoint(Vector2 {
                x: 0.0,
                y: rect.top,
            });
            brush.SetEndPoint(Vector2 {
                x: 0.0,
                y: rect.bottom,
            });
            brush.SetOpacity(opacity);
            self.context.FillRectangle(&area(rect), brush);
        }
    }

    fn text(
        &self,
        text: &str,
        format: &IDWriteTextFormat,
        rect: Rect,
        colour: D2D1_COLOR_F,
        align: Align,
    ) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let alignment = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Middle => DWRITE_TEXT_ALIGNMENT_CENTER,
        };

        // SAFETY: see `fill`.
        unsafe {
            // Only fails for a value that is not an alignment.
            format.SetTextAlignment(alignment).ok();
            self.brush.SetColor(&colour);
            self.context.DrawText(
                &units,
                format,
                &area(rect),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn width(&self, text: &str, format: &IDWriteTextFormat) -> Result<f32> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();

        // SAFETY: the layout copies the text, and `metrics` is writable.
        unsafe {
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            self.fonts
                .CreateTextLayout(&units, format, 10_000.0, 100.0)?
                .GetMetrics(&mut metrics)?;
        }

        Ok(metrics.widthIncludingTrailingWhitespace.ceil())
    }

    fn title_bar(&self, view: &View, layout: &Layout, opacity: f32, report: &mut Report) {
        if opacity <= 0.0 {
            return;
        }

        if layout.solid_title {
            self.fill(layout.title, BACKGROUND);
        } else {
            let shaded = Rect {
                bottom: 84.0,
                ..layout.title
            };
            self.gradient(&self.top_shade, shaded, opacity);
        }

        // SAFETY: see `fill`.
        unsafe { self.brush.SetOpacity(opacity) };
        let name = match view.name.as_str() {
            "" => "Feather Player",
            name => name,
        };
        let colour = if layout.solid_title { TITLE } else { WHITE };
        let text = Rect {
            left: 12.0,
            right: layout.title_end - 8.0,
            ..layout.title
        };
        self.text(name, &self.formats.small, text, colour, Align::Left);

        for (part, glyph) in [
            (Part::Minimize, "\u{e921}"),
            (
                Part::Maximize,
                if view.maximized {
                    "\u{e923}"
                } else {
                    "\u{e922}"
                },
            ),
            (Part::Close, "\u{e8bb}"),
        ] {
            let Some(rect) = layout.part(part) else {
                continue;
            };

            if view.hover == Some(part) {
                let back = match part {
                    Part::Close if view.pressed == Some(part) => colour_of_close(0xb0),
                    Part::Close => colour_of_close(0xff),
                    _ if view.pressed == Some(part) => colour_of_hover(0x2e),
                    _ => colour_of_hover(0x1a),
                };
                self.fill(rect, back);
            }

            self.text(glyph, &self.formats.small_icon, rect, WHITE, Align::Middle);
        }

        if let (Some(rect), Some((words, usable))) = (layout.part(Part::Update), &view.update) {
            self.update_button(view, rect, words, *usable);
            report.update.clone_from(words);
        }

        // SAFETY: see `fill`.
        unsafe { self.brush.SetOpacity(1.0) };
    }

    fn update_button(&self, view: &View, rect: Rect, words: &str, usable: bool) {
        let button = Rect {
            left: rect.left + 4.0,
            top: rect.top + 5.0,
            right: rect.right - 4.0,
            bottom: rect.bottom - 5.0,
        };
        let (back, ink) = match view.hover == Some(Part::Update) {
            _ if !usable => (colour(0xe9a44c40), WHITE),
            true => (ACCENT_HOVER, ACCENT_INK),
            false => (ACCENT, ACCENT_INK),
        };
        self.round(button, 5.0, back);
        self.text(words, &self.formats.heading, button, ink, Align::Middle);

        if view.focus == Some(Part::Update) {
            self.ring(button);
        }
    }

    /// The focus ring of a button that has the accent colour itself.
    fn ring(&self, button: Rect) {
        let ring = Rect {
            left: button.left - 3.0,
            top: button.top - 3.0,
            right: button.right + 3.0,
            bottom: button.bottom + 3.0,
        };
        self.outline(ring, 7.0, TEXT, 2.0);
    }

    /// The back of a button, as the mouse and the keyboard leave it, and the focus ring.
    fn button(&self, view: &View, part: Part, rect: Rect, on: bool) {
        let back = if view.pressed == Some(part) && view.hover == Some(part) {
            Some(colour_of_hover(0x2e))
        } else if on {
            Some(colour_of_hover(0x1f))
        } else {
            (view.hover == Some(part)).then(|| colour_of_hover(0x14))
        };

        if let Some(back) = back {
            self.round(rect, 5.0, back);
        }

        if view.focus == Some(part) {
            self.outline(rect, 5.0, ACCENT, 2.0);
        }
    }

    fn controls(
        &mut self,
        view: &View,
        playback: &Playback,
        layout: &Layout,
        opacity: f32,
    ) -> Result<()> {
        // SAFETY: see `fill`.
        unsafe { self.brush.SetOpacity(opacity) };
        let situation = Situation {
            current: view.current,
            count: view.files.paths.len(),
            position: playback.position,
            duration: playback.duration,
            failed: playback.failed,
        };

        for (part, rect) in &layout.parts {
            let (part, rect) = (*part, *rect);

            match part {
                Part::Seek => self.seek_bar(view, playback, layout, rect)?,
                Part::Play | Part::Previous | Part::Next => {
                    let (glyph, format) = match part {
                        Part::Previous => (self.glyphs.previous, &self.formats.icon),
                        Part::Next => (self.glyphs.next, &self.formats.icon),
                        _ if playback.stopped => (self.glyphs.play, &self.formats.large_icon),
                        _ => (self.glyphs.pause, &self.formats.large_icon),
                    };
                    let colour = self.dimmable(view, part, rect, false, &situation);
                    self.text(glyph, format, rect, colour, Align::Middle);
                }
                Part::Mute => {
                    self.button(view, part, rect, false);
                    let glyph = match view.volume {
                        _ if view.muted => "\u{e74f}",
                        volume if volume <= 0.0 => "\u{e992}",
                        volume if volume < 0.5 => "\u{e993}",
                        _ => "\u{e767}",
                    };
                    self.text(glyph, &self.formats.icon, rect, WHITE, Align::Middle);
                }
                Part::Volume => self.volume_bar(view, rect),
                Part::Time => {
                    self.button(view, part, rect, false);
                    let shown = view
                        .drag
                        .zip(playback.duration)
                        .map_or(playback.position, |(at, duration)| at * duration);
                    let duration = playback.duration.filter(|_| layout.length);
                    let (position, rest) = layout::time_text(shown, duration, view.time_left);
                    let split = rect.left + 4.0 + self.width(&position, &self.formats.body)?;
                    let first = Rect {
                        left: rect.left + 4.0,
                        ..rect
                    };
                    self.text(&position, &self.formats.body, first, TEXT, Align::Left);
                    let second = Rect {
                        left: split,
                        ..rect
                    };
                    let dim = colour(0xffffffa0);
                    self.text(&rest, &self.formats.body, second, dim, Align::Left);
                }
                Part::Speed => {
                    let on = matches!(view.menu, Some((MenuKind::Speed, _)));
                    let colour = self.dimmable(view, part, rect, on, &situation);
                    let text = layout::speed_text(view.speed);
                    self.text(&text, &self.formats.body, rect, colour, Align::Middle);
                }
                Part::Files => {
                    self.button(view, part, rect, view.list);
                    self.text("\u{e8fd}", &self.formats.icon, rect, WHITE, Align::Middle);
                }
                Part::Tracks => {
                    let on = matches!(view.menu, Some((MenuKind::Tracks, _)));
                    self.button(view, part, rect, on);
                    self.text("\u{e7f0}", &self.formats.icon, rect, WHITE, Align::Middle);
                }
                Part::FullScreen => {
                    self.button(view, part, rect, false);
                    let glyph = if view.full_screen {
                        "\u{e73f}"
                    } else {
                        "\u{e740}"
                    };
                    self.text(glyph, &self.formats.icon, rect, WHITE, Align::Middle);
                }
                Part::Minimize
                | Part::Maximize
                | Part::Close
                | Part::Update
                | Part::Open
                | Part::List
                | Part::Choice(_)
                | Part::Recent(_) => {}
            }
        }

        // SAFETY: see `fill`.
        unsafe { self.brush.SetOpacity(1.0) };

        Ok(())
    }

    /// Draws the back of a button that may be dimmed, and returns the colour of its glyph.
    fn dimmable(
        &self,
        view: &View,
        part: Part,
        rect: Rect,
        on: bool,
        situation: &Situation,
    ) -> D2D1_COLOR_F {
        if layout::usable(part, situation) {
            self.button(view, part, rect, on);
            return WHITE;
        }

        colour(0xffffff59)
    }

    fn seek_bar(
        &self,
        view: &View,
        playback: &Playback,
        layout: &Layout,
        rect: Rect,
    ) -> Result<()> {
        let (start, length) = layout::track(Part::Seek, rect);
        let top = rect.top + 10.0;
        let bar = |from: f32, to: f32| Rect::new(start + from, top, (to - from).max(0.0), 4.0);

        let Some(duration) = playback.duration.filter(|duration| *duration > 0.0) else {
            self.round(bar(0.0, length), 2.0, colour(0xffffff30));
            return Ok(());
        };

        let played = view
            .drag
            .unwrap_or(playback.position / duration)
            .clamp(0.0, 1.0) as f32
            * length;
        self.round(bar(0.0, length), 2.0, colour(0xffffff66));
        let pointed = (view.hover == Some(Part::Seek) || view.drag.is_some())
            .then(|| layout::fraction(Part::Seek, rect, view.pointer));

        if let Some(pointed) = pointed {
            self.fill(bar(played, pointed as f32 * length), colour(0xffffff70));
        }

        self.round(bar(0.0, played), 2.0, ACCENT);

        if view.focus == Some(Part::Seek) {
            self.outline(
                Rect::new(rect.left + 6.0, top - 6.0, rect.width() - 12.0, 16.0),
                5.0,
                ACCENT,
                2.0,
            );
        }

        if pointed.is_some() || view.focus == Some(Part::Seek) {
            self.dot(start + played, top + 2.0, 6.0, WHITE);
        }

        if let Some(pointed) = pointed {
            let text = layout::clock_text(pointed * duration);
            let width = self.width(&text, &self.formats.small)? + 14.0;
            let left = (start + pointed as f32 * length - width / 2.0)
                .clamp(layout.stage.left + 2.0, layout.stage.right - width - 2.0);
            let pill = Rect::new(left, top - 26.0, width, 20.0);
            self.round(pill, 4.0, colour(0x000000cc));
            self.text(&text, &self.formats.small, pill, WHITE, Align::Middle);
        }

        Ok(())
    }

    fn volume_bar(&self, view: &View, rect: Rect) {
        let (start, length) = layout::track(Part::Volume, rect);
        let middle = (rect.top + rect.bottom) / 2.0;
        let filled = if view.muted {
            0.0
        } else {
            view.volume * length
        };
        self.round(
            Rect::new(start, middle - 2.0, length, 4.0),
            2.0,
            colour(0xffffff66),
        );
        self.round(Rect::new(start, middle - 2.0, filled, 4.0), 2.0, WHITE);

        if view.focus == Some(Part::Volume) {
            self.outline(rect, 5.0, ACCENT, 2.0);
        }

        if view.hover == Some(Part::Volume) || view.focus == Some(Part::Volume) {
            self.dot(start + filled, middle, 6.0, WHITE);
        }
    }

    /// The recent files, each with where it was left or how long it is.
    fn recent(&self, view: &View, layout: &Layout, report: &mut Report) -> Result<()> {
        for (part, row) in &layout.parts {
            let Part::Recent(index) = *part else {
                continue;
            };
            let Some((name, time)) = view.recent.get(index) else {
                continue;
            };

            if view.hover == Some(*part) {
                self.round(*row, 5.0, colour_of_hover(0x10));
            }

            if view.focus == Some(*part) {
                self.outline(*row, 5.0, ACCENT, 2.0);
            }

            let width = self.width(time, &self.formats.small)?;
            let right = Rect {
                left: row.right - 10.0 - width,
                right: row.right - 10.0,
                ..*row
            };
            self.text(time, &self.formats.small, right, DIM, Align::Left);
            let left = Rect {
                left: row.left + 10.0,
                right: right.left - 10.0,
                ..*row
            };
            self.text(name, &self.formats.body, left, TEXT, Align::Left);
            report.recent += &format!("{name}|{time}\n");
        }

        Ok(())
    }

    fn empty(&self, view: &View, layout: &Layout, report: &mut Report) -> Result<()> {
        self.recent(view, layout, report)?;
        let Some(button) = layout.part(Part::Open) else {
            return Ok(());
        };
        let back = if view.hover == Some(Part::Open) {
            ACCENT_HOVER
        } else {
            ACCENT
        };
        self.round(button, 5.0, back);
        self.text(
            "Open file",
            &self.formats.button,
            button,
            ACCENT_INK,
            Align::Middle,
        );

        if view.focus == Some(Part::Open) {
            self.ring(button);
        }

        let middle = (button.top + button.bottom) / 2.0;
        let width = self.width("Ctrl O", &self.formats.key)? + 14.0;
        let key = Rect::new(button.right + layout::OPEN_GAP, middle - 9.0, width, 18.0);
        self.outline(key, 4.0, colour(0xffffff30), 1.0);
        self.text("Ctrl O", &self.formats.key, key, DIM, Align::Middle);
        let after = key.right + layout::OPEN_GAP;
        let hint = Rect::new(after, button.top, 200.0, button.height());
        self.text(
            "or drop it here",
            &self.formats.body,
            hint,
            DIM,
            Align::Left,
        );

        Ok(())
    }

    fn music(&mut self, view: &View, playback: &Playback, layout: &Layout) -> Result<()> {
        let stage = layout.stage;
        let room = stage.bottom - layout::BAR_HEIGHT - stage.top;
        let top = stage.top + ((room - layout::COVER) / 2.0).max(8.0);
        let cover = Rect::new(16.0, top, layout::COVER, layout::COVER);

        match &playback.cover {
            Some(pixels) => {
                let brush = self.cover_brush(pixels)?;
                // SAFETY: see `fill`.
                unsafe {
                    brush.SetTransform(&Matrix3x2::translation(cover.left, cover.top));
                    let shape = D2D1_ROUNDED_RECT {
                        rect: area(cover),
                        radiusX: 6.0,
                        radiusY: 6.0,
                    };
                    self.context.FillRoundedRectangle(&shape, &brush);
                }
            }
            None => {
                self.round(cover, 6.0, LINE);
                self.text("\u{e8d6}", &self.formats.note, cover, DIM, Align::Middle);
            }
        }

        let tags = &playback.tags;
        let title = match tags.title.as_str() {
            "" => view.name.as_str(),
            title => title,
        };
        let by: Vec<&str> = [&tags.artist, &tags.album]
            .into_iter()
            .filter(|part| !part.is_empty())
            .map(String::as_str)
            .collect();
        let by = by.join(" \u{b7} ");
        // The message of a damaged file takes the place of the format.
        let (last, colour) = match playback.message.as_str() {
            "" => (tags.format.as_str(), DIM),
            message => (message, ACCENT),
        };
        // Each line with the space above it and its height.
        let lines = [
            (title, &self.formats.title, TEXT, 0.0, 28.0),
            (by.as_str(), &self.formats.body, DIM, 2.0, 18.0),
            (last, &self.formats.small, colour, 12.0, 16.0),
        ];
        let height: f32 = lines
            .iter()
            .filter(|line| !line.0.is_empty())
            .map(|line| line.3 + line.4)
            .sum();
        let mut down = top + (layout::COVER - height) / 2.0;

        for (text, format, colour, space, line) in lines {
            if text.is_empty() {
                continue;
            }

            let rect = Rect {
                left: cover.right + 16.0,
                top: down + space,
                right: stage.right - 16.0,
                bottom: down + space + line,
            };
            down = rect.bottom;
            self.text(text, format, rect, colour, Align::Left);
        }

        Ok(())
    }

    /// The bitmap of the cover, made once for each cover.
    fn cover_brush(&mut self, pixels: &Arc<Vec<u8>>) -> Result<ID2D1BitmapBrush1> {
        if let Some((held, brush)) = &self.cover
            && Arc::ptr_eq(held, pixels)
        {
            return Ok(brush.clone());
        }

        let side = (pixels.len() / 4).isqrt() as u32;
        // This makes the bitmap `COVER` wide, whatever the screen's scaling is now.
        let dpi = side as f32 * 96.0 / layout::COVER;
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        let size = D2D_SIZE_U {
            width: side,
            height: side,
        };

        // SAFETY: `pixels` holds `side` rows of `side` BGRA pixels, which the bitmap copies.
        let brush = unsafe {
            let bitmap = self.context.CreateBitmap(
                size,
                Some(pixels.as_ptr().cast()),
                side * 4,
                &properties,
            )?;
            self.context.CreateBitmapBrush(&bitmap, None, None)?
        };
        self.cover = Some((pixels.clone(), brush.clone()));

        Ok(brush)
    }

    fn list(&self, view: &View, list: Rect) {
        self.fill(list, PANEL);

        if list.left > 0.0 {
            self.fill(Rect::new(list.left, list.top, 1.0, list.height()), LINE);
        } else {
            self.fill(Rect::new(list.left, list.top, list.width(), 1.0), LINE);
        }

        let paths = &view.files.paths;
        let count = match paths.len() {
            1 => "1 file".into(),
            count => format!("{count} files"),
        };
        let header = match view.files.folder.as_str() {
            "" => count,
            folder => format!("{folder} \u{b7} {count}"),
        };
        let text = Rect::new(list.left + 12.0, list.top + 6.0, list.width() - 24.0, 22.0);
        self.text(&header, &self.formats.heading, text, DIM, Align::Left);
        let rows = layout::rows(list);
        let first = (view.scroll / layout::LIST_ROW) as usize;
        let shown = (rows.height() / layout::LIST_ROW) as usize + 2;

        // SAFETY: popped below, within the same drawing.
        unsafe {
            self.context
                .PushAxisAlignedClip(&area(rows), D2D1_ANTIALIAS_MODE_ALIASED);
        }

        for (index, path) in paths.iter().enumerate().skip(first).take(shown) {
            let row = layout::row(list, index, view.scroll);
            let current = index == view.current;

            if current {
                self.fill(row, colour(0xe9a44c17));
                self.fill(Rect::new(row.left, row.top, 2.0, row.height()), ACCENT);
            } else if view.list_hover == Some(index) && view.hover == Some(Part::List) {
                self.fill(row, colour_of_hover(0x14));
            }

            if view.focus == Some(Part::List) && view.list_focus == Some(index) {
                self.outline(row, 3.0, ACCENT, 2.0);
            }

            let text = Rect {
                left: row.left + 12.0,
                right: row.right - 12.0,
                ..row
            };
            let colour = if current { ACCENT } else { TEXT };
            let name = playlist::name(path);
            self.text(&name, &self.formats.small, text, colour, Align::Left);
        }

        // SAFETY: pushed above.
        unsafe { self.context.PopAxisAlignedClip() };
    }

    fn popup(&self, rect: Rect, radius: f32) {
        self.round(rect, radius, POPUP);
        self.outline(rect, radius, colour(0xffffff1c), 1.0);
    }

    fn menu(&self, view: &View, layout: &Layout, button: Rect, highlighted: usize) {
        let height = layout.stage.bottom;
        let menu = layout::menu(button, height);
        self.popup(menu, 7.0);

        for (index, speed) in SPEEDS.into_iter().enumerate() {
            let item = layout::menu_item(menu, index);

            if index == highlighted {
                self.round(item, 4.0, colour_of_hover(0x14));
            }

            let text = Rect {
                left: item.left + 9.0,
                ..item
            };
            let label = layout::speed_text(speed);
            self.text(&label, &self.formats.body, text, TEXT, Align::Left);

            if speed == view.speed {
                let check = Rect {
                    left: item.right - 24.0,
                    ..item
                };
                self.text(
                    "\u{e73e}",
                    &self.formats.small_icon,
                    check,
                    ACCENT,
                    Align::Middle,
                );
            }
        }
    }

    /// Draws the tooltip that is wanted, and returns the part that it is of.
    fn tooltip(&self, view: &View, playback: &Playback, layout: &Layout) -> Result<Option<Part>> {
        let Some(part) = view.tooltip else {
            return Ok(None);
        };

        // A row of the list: its whole name, when it did not fit.
        if part == Part::List {
            let (Some(list), Some(index)) = (layout.list, view.list_hover) else {
                return Ok(None);
            };
            let Some(name) = view.files.paths.get(index).map(|path| playlist::name(path)) else {
                return Ok(None);
            };

            if self.width(&name, &self.formats.small)? <= list.width() - 24.0 {
                return Ok(None);
            }

            let row = layout::row(list, index, view.scroll);
            self.whole_name(&name, row, layout.title.right)?;

            return Ok(Some(part));
        }

        let Some(button) = layout.part(part) else {
            return Ok(None);
        };
        let (name, key) = match part {
            Part::Play if playback.stopped => ("Play", "Space"),
            Part::Play => ("Pause", "Space"),
            Part::Previous => ("Previous file", "P"),
            Part::Next => ("Next file", "N"),
            Part::Mute if view.muted => ("Unmute", "M"),
            Part::Mute => ("Mute", "M"),
            Part::Speed => ("Speed", "[ ]"),
            Part::Files => ("Files in this folder", "L"),
            Part::Tracks => ("Sound and subtitles", "T"),
            Part::FullScreen if view.full_screen => ("Leave full screen", "F"),
            Part::FullScreen => ("Full screen", "F"),
            _ => return Ok(None),
        };
        let name_width = self.width(name, &self.formats.small)?;
        let key_width = self.width(key, &self.formats.small)?;
        let width = name_width + 6.0 + key_width + 16.0;
        let rect = layout::tooltip(button, layout.stage, width);
        self.popup(rect, 4.0);
        let text = Rect {
            left: rect.left + 8.0,
            ..rect
        };
        self.text(name, &self.formats.small, text, TEXT, Align::Left);
        let text = Rect {
            left: rect.left + 8.0 + name_width + 6.0,
            ..rect
        };
        self.text(key, &self.formats.small, text, DIM, Align::Left);

        Ok(Some(part))
    }

    /// A popup with the whole of a name, on as many lines as it takes within `window_width`.
    fn whole_name(&self, name: &str, row: Rect, window_width: f32) -> Result<Rect> {
        let units: Vec<u16> = name.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();

        // SAFETY: the layout copies the text, and `metrics` is writable.
        let text = unsafe {
            self.formats
                .small
                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            let widest = window_width - 24.0;
            let text =
                self.fonts
                    .CreateTextLayout(&units, &self.formats.small, widest, 10_000.0)?;
            // A file name often has no space to break at.
            text.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
            text.GetMetrics(&mut metrics)?;
            text.SetMaxWidth(metrics.width.ceil())?;
            text.SetMaxHeight(metrics.height)?;

            text
        };
        let width = metrics.width.ceil() + 16.0;
        let height = metrics.height.ceil() + 6.0;
        let rect = layout::list_tooltip(row, width, height);
        self.popup(rect, 4.0);

        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.brush.SetColor(&TEXT);
            let origin = Vector2 {
                x: rect.left + 8.0,
                y: rect.top + 3.0,
            };
            self.context
                .DrawTextLayout(origin, &text, &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        Ok(rect)
    }
}

fn colour_of_hover(alpha: u32) -> D2D1_COLOR_F {
    colour(0xffffff00 | alpha)
}

fn colour_of_close(alpha: u32) -> D2D1_COLOR_F {
    colour(0xc42b1c00 | alpha)
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

    use super::*;
    use crate::layout::{Shape, layout};

    const SIZE: (u32, u32) = (600, 300);

    /// What the painter draws for a video of 600 x 300 at 96 DPI, as the colour of each pixel.
    struct Canvas {
        gpu: Gpu,
        painter: Painter,
        texture: ID3D11Texture2D,
    }

    impl Canvas {
        fn new() -> Canvas {
            let gpu = Gpu::new(false).unwrap();
            let painter = Painter::new(&gpu).unwrap();
            let description = D3D11_TEXTURE2D_DESC {
                Width: SIZE.0,
                Height: SIZE.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut texture = None;
            // SAFETY: the description is complete and `texture` is writable.
            unsafe {
                gpu.device
                    .CreateTexture2D(&description, None, Some(&mut texture))
                    .unwrap()
            };

            Canvas {
                gpu,
                painter,
                texture: texture.unwrap(),
            }
        }

        /// The red of the pixel after drawing.
        fn red(&mut self, view: &View, playback: &Playback, at: (f32, f32)) -> u8 {
            let layout = layout(&Shape {
                width: SIZE.0 as f32,
                height: SIZE.1 as f32,
                kind: playback.kind,
                duration: playback.duration,
                list: view.list,
                ..Shape::default()
            });
            self.painter
                .draw(&self.texture, 96.0, view, playback, &layout, 1.0, None)
                .unwrap();
            let mut description = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: the texture is live, the copy is made for reading, and it is unmapped after
            // the one pixel is read.
            unsafe {
                self.texture.GetDesc(&mut description);
                description.Usage = D3D11_USAGE_STAGING;
                description.BindFlags = 0;
                description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                let mut copy = None;
                self.gpu
                    .device
                    .CreateTexture2D(&description, None, Some(&mut copy))
                    .unwrap();
                let copy = copy.unwrap();
                self.gpu.context.CopyResource(&copy, &self.texture);
                let mut pixels = D3D11_MAPPED_SUBRESOURCE::default();
                self.gpu
                    .context
                    .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut pixels))
                    .unwrap();
                let row = at.1 as usize * pixels.RowPitch as usize;
                let red = *pixels.pData.cast::<u8>().add(row + at.0 as usize * 4 + 2);
                self.gpu.context.Unmap(&copy, 0);

                red
            }
        }
    }

    #[test]
    fn what_is_said_over_the_list_is_drawn_on_top_of_it() {
        let mut canvas = Canvas::new();
        let mut view = View {
            list: true,
            shown: true,
            hover: Some(Part::Seek),
            // At the far right, where the list lies.
            pointer: 560.0,
            ..View::default()
        };
        let playback = Playback {
            kind: Kind::Video,
            duration: Some(100.0),
            message: "Parts of this file are damaged, and this message is long".into(),
            ..Playback::default()
        };
        // Inside the pill of the time under the mouse, left of its digits.
        let pill = (541.0, 300.0 - 68.0);
        // Inside the message, right of its words and over the list.
        let width = canvas
            .painter
            .width(&playback.message, &canvas.painter.formats.body)
            .unwrap()
            + 20.0;
        let message = (300.0 + width / 2.0 - 4.0, 300.0 - 84.0);
        assert!(message.0 > 354.0);

        // The panel of the list is lighter than both.
        let panel = canvas.red(&view, &playback, (500.0, 150.0));
        assert!(panel > 20, "{panel}");
        assert!(canvas.red(&view, &playback, pill) < 12);
        assert!(canvas.red(&view, &playback, message) < 12);

        view.hover = None;
        assert_eq!(canvas.red(&view, &playback, pill), panel);
    }

    #[test]
    fn the_words_of_the_update_button_fit_in_it() {
        let painter = Painter::new(&Gpu::new(false).unwrap()).unwrap();

        for words in [
            "Update to 10.20.30",
            "Updating 100 %",
            "Restart to update",
            "Try update again",
            "Download 10.20.30",
        ] {
            let width = painter.width(words, &painter.formats.heading).unwrap();
            assert!(width <= layout::UPDATE_WIDTH - 12.0, "{words}: {width}");
        }
    }

    #[test]
    fn a_long_name_shows_whole_on_several_lines() {
        let mut canvas = Canvas::new();
        let name = "a_very_long_name_without_any_space_".repeat(6);
        let row = Rect::new(350.0, 100.0, 250.0, 27.0);
        let view = View::default();
        let playback = Playback::default();
        // A drawing has to be under way.
        canvas.red(&view, &playback, (0.0, 0.0));
        let painter = &canvas.painter;
        // SAFETY: the context has the target of the drawing above, and the two calls pair.
        let rect = unsafe {
            painter.context.SetTarget(painter.target.as_ref().unwrap());
            painter.context.BeginDraw();
            let rect = painter.whole_name(&name, row, 600.0).unwrap();
            painter.context.EndDraw(None, None).unwrap();

            rect
        };

        assert!(
            rect.height() > 40.0 && rect.left >= 4.0 && rect.right <= 600.0,
            "{rect:?}"
        );
    }
}
