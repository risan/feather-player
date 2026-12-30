//! Draws the window's own parts with Direct2D, over the picture or instead of one.

mod controls;
mod menus;
mod pages;
mod subtitles;
mod tools;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::core::{Interface, Result};

use crate::chapters::Chapter;
use crate::layout::{Kind, Layout, MenuKind, Part, Rect, Row};
use crate::media::Tags;
use crate::subtitle::Text;
use crate::video::Gpu;
pub use menus::keys_text;
use subtitles::{Said, Seen};
use tools::*;

/// The files of the list and the name of where they are.
#[derive(Clone, Default, PartialEq)]
pub struct Files {
    pub folder: String,
    pub paths: Arc<Vec<PathBuf>>,
}

/// The names of the recent files, and where each was left or how long it is.
pub type Recent = Vec<(String, String)>;

/// What the window wants to be seen, besides what the player knows.
#[derive(Default, PartialEq)]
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
    /// Where the mouse is, across the window, while it is on the seek bar or drags it.
    pub pointer: Option<f32>,
    /// Where the seek bar is being dragged to.
    pub drag: Option<f64>,
    /// The menu that is open, and its highlighted choice.
    pub menu: Option<(MenuKind, usize)>,
    /// The rows of the tracks menu, and how far it is scrolled.
    pub rows: Arc<Vec<Row>>,
    pub menu_scroll: f32,
    /// What the keys do is shown.
    pub keys: bool,
    /// The recent files of the empty window.
    pub recent: Arc<Recent>,
    pub tooltip: Option<Part>,
    /// Says what a key did, while the controls do not.
    pub label: Option<String>,
    pub time_left: bool,
    pub volume: f32,
    pub muted: bool,
    pub speed: f64,
    /// The words of the update button, and whether it can be pressed.
    pub update: Option<(String, bool)>,
    /// What pressing it does.
    pub update_hint: &'static str,
}

/// What the player knows at the moment of drawing.
#[derive(Default)]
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
    pub chapters: Arc<Vec<Chapter>>,
    /// There are sound or subtitle tracks to choose from.
    pub tracks: bool,
}

/// The picture under a scene.
#[derive(Clone, Copy)]
pub struct Film {
    pub area: Rect,
    /// How many pixels of the file it is wide and high.
    pub pixels: (i32, i32),
}

/// What is drawn besides the picture.
pub struct Scene<'a> {
    pub view: &'a View,
    pub playback: &'a Playback,
    pub layout: &'a Layout,
    /// How solid the controls of a video are, from 0 to 1.
    pub controls: f32,
}

/// What a drawing put on the screen, in words, for `scripts/drive.ps1` to check.
#[derive(Clone, Default)]
pub struct Report {
    pub tooltip: Option<Part>,
    /// The words of that tooltip, when it is that of a control.
    pub words: String,
    pub subtitle: Arc<str>,
    /// Where the subtitle went.
    pub subtitle_box: Rect,
    /// Where the picture under it is.
    pub picture: Rect,
    pub menu: String,
    pub recent: String,
    pub label: String,
    pub update: String,
    pub keys: String,
    /// The time under the mouse on the seek bar, and its chapter.
    pub place: String,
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
    seen: Option<Seen>,
    /// See `Painter::units`.
    units: RefCell<Vec<u16>>,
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
        let (formats, glyphs) = Formats::new(&fonts)?;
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
            seen: None,
            units: RefCell::default(),
            target: None,
        })
    }

    /// Releases the hold on the back buffer, which a resize needs.
    pub fn release_target(&mut self) {
        self.target = None;
    }

    /// Nothing is drawn over the film, so the card need not hold the last picture subtitle.
    pub fn rest(&mut self) {
        self.seen = None;
    }

    /// Draws over `back_buffer`. `film` is the picture under the scene, if there is one.
    pub fn draw(
        &mut self,
        back_buffer: &ID3D11Texture2D,
        dpi: f32,
        scene: &Scene,
        film: Option<Film>,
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

            if film.is_none() {
                let black = matches!(scene.playback.kind, Kind::Video | Kind::Opening);
                let background = if black {
                    colour(0x000000ff)
                } else {
                    BACKGROUND
                };
                self.context.Clear(Some(&background));
            }
        }

        let mut report = Report {
            picture: film.map(|film| film.area).unwrap_or_default(),
            ..Report::default()
        };
        let result = self.parts(scene, film, &mut report);

        // SAFETY: ends the drawing begun above.
        unsafe {
            let ended = self.context.EndDraw(None, None);
            self.context.SetTarget(None);

            ended.and(result).map(|()| report)
        }
    }

    fn parts(&mut self, scene: &Scene, film: Option<Film>, report: &mut Report) -> Result<()> {
        let Scene {
            view,
            playback,
            layout,
            controls,
        } = *scene;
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
            self.gradient(&self.bottom_shade, top, opacity);
        }

        // The message of a damaged file has its own place above the bottom.
        let message_top = layout.stage.bottom - if opacity > 0.0 { 96.0 } else { 40.0 };

        let image = playback.said.iter().rfind(|text| text.image.is_some());

        // Its pictures hold memory of the graphics card.
        if image.is_none() {
            self.seen = None;
        }

        if let Some(film) = film
            && !playback.said.is_empty()
        {
            let lowest = (!playback.message.is_empty()).then_some(message_top - 4.0);

            match image {
                Some(image) => {
                    self.picture_subtitle(image, film, layout, opacity, lowest, report);
                }
                None => {
                    self.subtitles(&playback.said, film.area, layout, opacity, lowest, report)?;
                }
            }
        }

        // Under the controls and the messages, which must be read over it.
        if let Some(list) = layout.list {
            self.list(view, list);
        }

        if opacity > 0.0 {
            self.controls(scene, opacity, report)?;
        }

        if video && !playback.message.is_empty() {
            let middle = (layout.stage.left + layout.stage.right) / 2.0;
            let width = self.width(&playback.message, &self.formats.body)? + 20.0;
            let width = width.min(layout.stage.width() - 16.0);
            let pill = Rect::new(middle - width / 2.0, message_top, width, 24.0);
            self.pill(&playback.message, &self.formats.body, pill, TEXT);
        }

        if let Some(label) = &view.label {
            let width = self.width(label, &self.formats.body)? + 20.0;
            let width = width.min(layout.stage.width() - 24.0);
            let pill = Rect::new(12.0, layout.title.bottom + 8.0, width, 26.0);
            self.pill(label, &self.formats.body, pill, WHITE);
            report.label.clone_from(label);
        }

        if opacity <= 0.0 {
            return Ok(());
        }

        match view.menu {
            Some((MenuKind::Speed, highlighted)) => self.speeds(view, layout, highlighted),
            Some((MenuKind::Tracks, highlighted)) => {
                self.tracks(view, layout, highlighted, report)?
            }
            None => {}
        }

        report.tooltip = self.tooltip(scene, report)?;

        if view.keys {
            self.keys(layout, report)?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

    use super::*;
    use crate::layout::{Shape, UPDATE_WIDTH, layout};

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
            let scene = Scene {
                view,
                playback,
                layout: &layout,
                controls: 1.0,
            };
            self.painter
                .draw(&self.texture, 96.0, &scene, None)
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
            // At the far right, where the list lies.
            pointer: Some(560.0),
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

        view.pointer = None;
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
            assert!(width <= UPDATE_WIDTH - 12.0, "{words}: {width}");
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
