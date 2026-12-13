use super::*;
use image::ImageEncoder;
use objc2::AnyThread;
use objc2_avf_audio::{AVSpeechSynthesizer, AVSpeechUtterance};
use objc2_core_foundation::{CGPoint, CGRect, CGSize, CFURL};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGPDFBox, CGPDFDocument, CGPDFPage,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest};

// CoreGraphics documents are thread-bound. Open one handle per render worker.
pub struct Renderer(std::path::PathBuf);
impl Renderer {
    pub fn open(path: &Path) -> Result<Self, String> {
        Ok(Self(path.canonicalize().map_err(err)?))
    }
    pub fn tile(&self, no: u32, bbox: Rect, width: u32) -> Result<image::RgbaImage, String> {
        let mut data = self.draw(no, bbox, width)?;
        for pixel in data.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Ok(data)
    }
    pub fn png(&self, no: u32, bbox: Rect, width: u32) -> Result<Vec<u8>, String> {
        let data = self.draw(no, bbox, width)?;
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
    fn draw(&self, no: u32, bbox: Rect, width: u32) -> Result<image::RgbaImage, String> {
        let url = CFURL::from_file_path(&self.0).ok_or("无效文件地址")?;
        let doc = CGPDFDocument::with_url(Some(&url)).ok_or("无法打开 PDF")?;
        let page = CGPDFDocument::page(Some(&doc), no as usize).ok_or("页码不可用")?;
        let rect = CGPDFPage::box_rect(Some(&page), CGPDFBox::CropBox);
        let mut aspect = rect.size.height / rect.size.width;
        if CGPDFPage::rotation_angle(Some(&page)) % 180 != 0 {
            aspect = 1. / aspect;
        }
        let b = bbox.clip();
        if b.w <= 0. || b.h <= 0. {
            return Err("无效裁剪范围".into());
        }
        let w = width.clamp(1, 4096) as usize;
        let h = (w as f64 * aspect * b.h as f64 / b.w as f64)
            .round()
            .clamp(1., 4096.) as usize;
        let mut pixels = vec![255u8; w * h * 4];
        let space = CGColorSpace::new_device_rgb().ok_or("缺少 RGB 色彩空间")?;
        // The Vec is not moved or resized until the drawing context is released.
        let ctx = unsafe {
            CGBitmapContextCreate(pixels.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), 1)
        }
        .ok_or("创建页面位图失败")?;
        let full_w = w as f64 / b.w as f64;
        let full_h = h as f64 / b.h as f64;
        let target = CGRect::new(
            CGPoint::new(-full_w * b.x as f64, -full_h * (1. - b.bottom()) as f64),
            CGSize::new(full_w, full_h),
        );
        CGContext::concat_ctm(
            Some(&ctx),
            CGPDFPage::drawing_transform(Some(&page), CGPDFBox::CropBox, target, 0, true),
        );
        CGContext::draw_pdf_page(Some(&ctx), Some(&page));
        drop(ctx);
        image::RgbaImage::from_raw(w as u32, h as u32, pixels)
            .ok_or_else(|| "系统页面像素格式无效".into())
    }
    pub fn ocr(&self, no: u32, height: f32, _words: &mut Vec<Word>) -> Result<Vec<Block>, String> {
        let data = NSData::with_bytes(&self.png(no, Rect::FULL, 1800)?);
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&[
            NSString::from_str("en-US"),
            NSString::from_str("zh-Hans"),
        ]));
        let handler = VNImageRequestHandler::initWithData_options(
            VNImageRequestHandler::alloc(),
            &data,
            &NSDictionary::new(),
        );
        handler
            .performRequests_error(&NSArray::<VNRequest>::from_slice(&[&request]))
            .map_err(err)?;
        let mut blocks = vec![];
        if let Some(lines) = request.results() {
            for line in lines.iter() {
                let Some(candidate) = line.topCandidates(1).firstObject() else {
                    continue;
                };
                let r = unsafe { line.boundingBox() };
                let bbox = Rect {
                    x: r.origin.x as f32,
                    y: 1. - (r.origin.y + r.size.height) as f32,
                    w: r.size.width as f32,
                    h: r.size.height as f32,
                };
                blocks.push(Block {
                    bbox,
                    text: candidate.string().to_string(),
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
    // Called on a blocking worker. Keep the synthesizer alive until it finishes.
    let voice = unsafe { AVSpeechSynthesizer::new() };
    let phrase = unsafe { AVSpeechUtterance::speechUtteranceWithString(&NSString::from_str(text)) };
    unsafe { voice.speakUtterance(&phrase) };
    while unsafe { voice.isSpeaking() } {
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    Ok(())
}
