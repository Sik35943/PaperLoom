use super::*;
#[cfg(windows)]
mod platform {
    use super::*;
    use windows::{
        core::HSTRING,
        Data::Pdf::{PdfDocument, PdfPageRenderOptions},
        Foundation,
        Graphics::Imaging::{BitmapDecoder, BitmapEncoder},
        Media::Ocr::OcrEngine,
        Storage::{
            StorageFile,
            Streams::{DataReader, InMemoryRandomAccessStream},
        },
    };

    #[derive(Clone, Copy)]
    enum Format {
        Bmp,
        Png,
        Jpeg,
    }

    // Windows caches decoded PDF resources at document scope. Keep a single
    // render in flight per document, including thumbnail requests.
    pub struct Renderer(PdfDocument, std::sync::Mutex<()>);
    impl Renderer {
        pub fn open(path: &Path) -> Result<Self, String> {
            let path = std::path::absolute(path).map_err(err)?;
            let path = path.to_string_lossy();
            let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))
                .and_then(|op| op.join())
                .map_err(err)?;
            Ok(Self(
                PdfDocument::LoadFromFileAsync(&file)
                    .and_then(|op| op.join())
                    .map_err(err)?,
                std::sync::Mutex::new(()),
            ))
        }
        fn stream(
            &self,
            no: u32,
            bbox: Rect,
            width: u32,
            format: Format,
        ) -> windows::core::Result<InMemoryRandomAccessStream> {
            let _guard = self.1.lock().unwrap_or_else(|e| e.into_inner());
            let page = self.0.GetPage(no.saturating_sub(1))?;
            let size = page.Size()?;
            let opts = PdfPageRenderOptions::new()?;
            let rect = bbox.clip();
            let src = Foundation::Rect {
                X: size.Width * rect.x,
                Y: size.Height * rect.y,
                Width: size.Width * rect.w,
                Height: size.Height * rect.h,
            };
            if src.Width <= 0. || src.Height <= 0. {
                return Err(windows::core::Error::new(
                    windows::core::HRESULT(0x80070057_u32 as i32),
                    "invalid PDF crop",
                ));
            }
            opts.SetSourceRect(src)?;
            let ratio = src.Height / src.Width;
            let w = (width.clamp(1, 4096) as f32).min(4096. / ratio).max(1.);
            opts.SetDestinationWidth(w.round() as u32)?;
            opts.SetDestinationHeight((w * ratio).round().clamp(1., 4096.) as u32)?;
            opts.SetIsIgnoringHighContrast(true)?;
            match format {
                Format::Bmp => opts.SetBitmapEncoderId(BitmapEncoder::BmpEncoderId()?)?,
                Format::Jpeg => opts.SetBitmapEncoderId(BitmapEncoder::JpegEncoderId()?)?,
                Format::Png => {}
            }
            let stream = InMemoryRandomAccessStream::new()?;
            page.RenderWithOptionsToStreamAsync(&stream, &opts)?
                .join()?;
            page.Close()?;
            stream.Seek(0)?;
            Ok(stream)
        }
        fn read_stream(stream: &InMemoryRandomAccessStream) -> Result<Vec<u8>, String> {
            let size = stream.Size().map_err(err)? as u32;
            let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).map_err(err)?)
                .map_err(err)?;
            let count = reader
                .LoadAsync(size)
                .and_then(|op| op.join())
                .map_err(err)?;
            let mut data = vec![0u8; count as usize];
            reader.ReadBytes(&mut data).map_err(err)?;
            let _ = reader.Close();
            Ok(data)
        }
        /// Fast direct BMP parser into GPUI's native BGRA8 buffer — skips WIC
        /// `BitmapDecoder` + `DetachPixelData` + duplicate `to_vec()` copies.
        fn parse_bmp_bgra(raw: &[u8]) -> Option<image::RgbaImage> {
            if raw.len() < 54 || &raw[0..2] != b"BM" {
                return None;
            }
            let off = u32::from_le_bytes(raw[10..14].try_into().ok()?) as usize;
            let dib_size = u32::from_le_bytes(raw[14..18].try_into().ok()?) as usize;
            if dib_size < 40 || off > raw.len() {
                return None;
            }
            let w = i32::from_le_bytes(raw[18..22].try_into().ok()?);
            let h_signed = i32::from_le_bytes(raw[22..26].try_into().ok()?);
            let bpp = u16::from_le_bytes(raw[28..30].try_into().ok()?);
            let comp = u32::from_le_bytes(raw[30..34].try_into().ok()?);
            if w <= 0 || h_signed == 0 || (comp != 0 && comp != 3) {
                return None;
            }
            let w = w as usize;
            let h = h_signed.unsigned_abs() as usize;
            let top_down = h_signed < 0;
            if bpp == 32 {
                let row_bytes = w * 4;
                if off + row_bytes * h > raw.len() {
                    return None;
                }
                let src = &raw[off..off + row_bytes * h];
                let mut out = vec![0u8; row_bytes * h];
                if top_down {
                    out.copy_from_slice(src);
                } else {
                    for y in 0..h {
                        let dst_off = y * row_bytes;
                        let src_off = (h - 1 - y) * row_bytes;
                        out[dst_off..dst_off + row_bytes]
                            .copy_from_slice(&src[src_off..src_off + row_bytes]);
                    }
                }
                // Ensure opaque alpha for PDF BGRA pages if Windows outputs alpha=0 on 32-bit BI_RGB
                if comp == 0 && out.as_chunks::<4>().0.iter().take(16).all(|p| p[3] == 0) {
                    for p in out.as_chunks_mut::<4>().0 {
                        p[3] = 255;
                    }
                }
                image::RgbaImage::from_raw(w as u32, h as u32, out)
            } else if bpp == 24 {
                let src_stride = (w * 3 + 3) & !3;
                if off + src_stride * h > raw.len() {
                    return None;
                }
                let src = &raw[off..];
                let mut out = vec![255u8; w * h * 4];
                for y in 0..h {
                    let sy = if top_down { y } else { h - 1 - y };
                    let srow = &src[sy * src_stride..sy * src_stride + w * 3];
                    let drow = &mut out[y * w * 4..(y + 1) * w * 4];
                    for x in 0..w {
                        drow[x * 4] = srow[x * 3];
                        drow[x * 4 + 1] = srow[x * 3 + 1];
                        drow[x * 4 + 2] = srow[x * 3 + 2];
                    }
                }
                image::RgbaImage::from_raw(w as u32, h as u32, out)
            } else {
                None
            }
        }
        /// Request an uncompressed tile in GPUI's BGRA format with minimal copies.
        pub fn tile(&self, no: u32, bbox: Rect, width: u32) -> Result<image::RgbaImage, String> {
            use windows::Graphics::Imaging::{
                BitmapAlphaMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
                ExifOrientationMode,
            };
            let stream = self.stream(no, bbox, width, Format::Bmp).map_err(err)?;
            if let Ok(raw) = Self::read_stream(&stream) {
                if let Some(img) = Self::parse_bmp_bgra(&raw) {
                    let _ = stream.Close();
                    return Ok(img);
                }
            }
            let _ = stream.Seek(0);
            let decoder = BitmapDecoder::CreateAsync(&stream)
                .and_then(|op| op.join())
                .map_err(err)?;
            let pixels = decoder
                .GetPixelDataTransformedAsync(
                    BitmapPixelFormat::Bgra8,
                    BitmapAlphaMode::Premultiplied,
                    &BitmapTransform::new().map_err(err)?,
                    ExifOrientationMode::IgnoreExifOrientation,
                    ColorManagementMode::DoNotColorManage,
                )
                .and_then(|op| op.join())
                .and_then(|provider| provider.DetachPixelData())
                .map_err(err)?;
            let _ = stream.Close();
            image::RgbaImage::from_raw(
                decoder.PixelWidth().map_err(err)?,
                decoder.PixelHeight().map_err(err)?,
                pixels.to_vec(),
            )
            .ok_or_else(|| "系统页面像素格式无效".into())
        }
        pub fn png(&self, no: u32, bbox: Rect, width: u32) -> Result<Vec<u8>, String> {
            let s = self.stream(no, bbox, width, Format::Png).map_err(err)?;
            let out = Self::read_stream(&s);
            let _ = s.Close();
            out
        }
        pub fn jpeg(&self, no: u32, bbox: Rect, width: u32) -> Result<Vec<u8>, String> {
            let s = self.stream(no, bbox, width, Format::Jpeg).map_err(err)?;
            let out = Self::read_stream(&s);
            let _ = s.Close();
            out
        }
        pub fn ocr(
            &self,
            no: u32,
            height: f32,
            words: &mut Vec<Word>,
        ) -> Result<Vec<Block>, String> {
            let stream = self
                .stream(no, Rect::FULL, 1800, Format::Bmp)
                .map_err(err)?;
            let decoder = BitmapDecoder::CreateAsync(&stream)
                .and_then(|op| op.join())
                .map_err(err)?;
            let bitmap = decoder
                .GetSoftwareBitmapAsync()
                .and_then(|op| op.join())
                .map_err(err)?;
            let w = bitmap.PixelWidth().map_err(err)? as f32;
            let h = bitmap.PixelHeight().map_err(err)? as f32;
            let engine = OcrEngine::TryCreateFromUserProfileLanguages()
                .map_err(|e| format!("请安装 Windows OCR 语言包。{e}"))?;
            let result = engine
                .RecognizeAsync(&bitmap)
                .and_then(|op| op.join())
                .map_err(err)?;
            let mut blocks = vec![];
            for line in result.Lines().map_err(err)? {
                let mut bbox: Option<Rect> = None;
                for word in line.Words().map_err(err)? {
                    let r = word.BoundingRect().map_err(err)?;
                    let r = Rect {
                        x: r.X / w,
                        y: r.Y / h,
                        w: r.Width / w,
                        h: r.Height / h,
                    };
                    words.push(Word {
                        suffix: None,
                        bbox: r,
                        text: word.Text().map_err(err)?.to_string(),
                    });
                    bbox = Some(bbox.map_or(r, |b| b.union(r)));
                }
                if let Some(bbox) = bbox {
                    blocks.push(Block {
                        bbox,
                        text: line.Text().map_err(err)?.to_string(),
                        size: height * bbox.h,
                        protected: false,
                        bg: None,
                    });
                }
            }
            Ok(blocks)
        }
    }
    pub fn speak(text: &str) -> Result<(), String> {
        use windows::Media::{
            Core::MediaSource, Playback::MediaPlayer, SpeechSynthesis::SpeechSynthesizer,
        };
        static PLAYER: std::sync::OnceLock<MediaPlayer> = std::sync::OnceLock::new();
        let synth = SpeechSynthesizer::new().map_err(err)?;
        let stream = synth
            .SynthesizeTextToStreamAsync(&HSTRING::from(text))
            .and_then(|op| op.join())
            .map_err(err)?;
        let source = MediaSource::CreateFromStream(&stream, &stream.ContentType().map_err(err)?)
            .map_err(err)?;
        if PLAYER.get().is_none() {
            let _ = PLAYER.set(MediaPlayer::new().map_err(err)?);
        }
        let player = PLAYER.get().unwrap();
        player.SetSource(&source).map_err(err)?;
        player.Play().map_err(err)
    }
    /// Release unused COM/WinRT libraries and compact the Win32 process heap
    /// after closing documents so freed pages are genuinely returned to the OS.
    pub fn trim_process_memory() {
        use windows::Win32::System::{
            Com::CoFreeUnusedLibrariesEx,
            Memory::{GetProcessHeap, HeapCompact},
        };
        unsafe {
            CoFreeUnusedLibrariesEx(0, Some(0));
            if let Ok(heap) = GetProcessHeap() {
                let _ = HeapCompact(heap, windows::Win32::System::Memory::HEAP_FLAGS(0));
            }
        }
    }
}
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::*;
    use image::ImageEncoder;

    pub struct Renderer(std::path::PathBuf);
    impl Renderer {
        pub fn open(path: &Path) -> Result<Self, String> {
            if !path.exists() {
                return Err(format!("找不到 PDF 文件：{}", path.display()));
            }
            Ok(Self(path.to_path_buf()))
        }
        pub fn tile(&self, no: u32, bbox: Rect, width: u32) -> Result<image::RgbaImage, String> {
            let b = bbox.clip();
            if b.w <= 0. || b.h <= 0. {
                return Err("无效裁剪范围".into());
            }
            let aspect = load(&self.0)
                .ok()
                .and_then(|doc| {
                    let (_, id) = doc.get_pages().into_iter().find(|&(n, _)| n == no)?;
                    let [x0, y0, x1, y1] = parser::bounds(&doc, id);
                    let w = (x1 - x0).abs();
                    let h = (y1 - y0).abs();
                    (w > 0. && h > 0.).then_some((h / w) as f64)
                })
                .unwrap_or(1.414);
            let w = width.clamp(1, 4096);
            let h = (w as f64 * aspect * b.h as f64 / b.w as f64)
                .round()
                .clamp(1., 4096.) as u32;
            image::RgbaImage::from_raw(w, h, vec![255u8; (w as usize) * (h as usize) * 4])
                .ok_or_else(|| "系统页面像素格式无效".into())
        }
        pub fn png(&self, no: u32, bbox: Rect, width: u32) -> Result<Vec<u8>, String> {
            let data = self.tile(no, bbox, width)?;
            let mut png = vec![];
            image::codecs::png::PngEncoder::new(&mut png)
                .write_image(
                    data.as_raw(),
                    data.width(),
                    data.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(err)?;
            Ok(png)
        }
        pub fn ocr(
            &self,
            _no: u32,
            _height: f32,
            _words: &mut Vec<Word>,
        ) -> Result<Vec<Block>, String> {
            Ok(vec![])
        }
    }
    pub fn speak(_text: &str) -> Result<(), String> {
        Err("当前平台暂不支持系统朗读".into())
    }
}
pub use platform::{speak, Renderer};

#[cfg(windows)]
pub use platform::trim_process_memory;
#[cfg(not(windows))]
pub fn trim_process_memory() {}

#[cfg(windows)]
pub fn ocr_available() -> bool {
    windows::Media::Ocr::OcrEngine::TryCreateFromUserProfileLanguages().is_ok()
}
#[cfg(target_os = "macos")]
pub fn ocr_available() -> bool {
    true
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn ocr_available() -> bool {
    false
}
