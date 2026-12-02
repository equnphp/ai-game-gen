use std::fmt;
use std::io::Cursor;

use flate2::{Decompress, FlushDecompress, Status};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue};
use sha2::{Digest, Sha256};

pub const MAX_SOURCE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_METADATA_BYTES: usize = 2 * 1024 * 1024;
const MAX_DIMENSION: u32 = 2048;
const MAX_CHUNKS: usize = 4096;
const DECODER_BUDGET: usize = 32 * 1024 * 1024;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug)]
pub struct CookError {
    pub code: &'static str,
    pub detail: String,
}

impl CookError {
    pub(crate) fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for CookError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}: {}", self.code, self.detail)
    }
}

impl std::error::Error for CookError {}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ImageSize {
    pub height: u32,
    pub width: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum ColorSpace {
    Srgb,
    Linear,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum AlphaMode {
    Straight,
    Premultiplied,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Filter {
    Nearest,
    Linear,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Wrap {
    Clamp,
    Repeat,
    Mirror,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Compression {
    Lossless,
    TargetProfile,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceBinding {
    pub asset_id: String,
    pub asset_version_id: String,
    pub source_hash: String,
    pub source_bytes: String,
    pub metadata_hash: String,
    pub metadata_bytes: String,
    pub media_type: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsBinding {
    pub document_id: String,
    pub document_version_id: String,
    pub schema_version: u32,
    pub hash: String,
    pub bytes: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CookRequest {
    pub source: SourceBinding,
    pub settings: SettingsBinding,
    pub cooker_build: String,
    pub profile_hash: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectSettings<'a> {
    #[serde(borrow)]
    units_per_meter: &'a RawValue,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata<'a> {
    asset_type: String,
    #[serde(borrow)]
    import_settings: ImportSettings<'a>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImportSettings<'a> {
    settings_kind: String,
    settings_version: u32,
    #[serde(borrow)]
    values: &'a serde_json::value::RawValue,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImageOptions {
    color_space: ColorSpace,
    alpha_mode: AlphaMode,
    filter: Filter,
    wrap: Wrap,
    mipmaps: bool,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    max_dimension: Option<u32>,
    compression: Compression,
    pixels_per_meter: Box<RawValue>,
}

#[derive(Debug)]
pub struct DecodedImage {
    pub size: ImageSize,
    pub pixels: Vec<u8>,
    pub diagnostics: Vec<&'static str>,
    max_dimension: Option<u32>,
    pixels_per_meter: Box<RawValue>,
}

#[derive(Clone, Debug, Serialize, Eq, PartialEq)]
pub struct PixelBlock {
    pub bytes: String,
    pub hash: String,
}

#[derive(Debug)]
pub struct CookedTexture {
    pub image: DecodedImage,
    pub cook_key: String,
    pub cook_key_preimage: Vec<u8>,
    pub texture_key: String,
    pub descriptor: Vec<u8>,
}

// 按 gg-json-v1 键顺序写出，像素密度保留 Core 原规范数字字节。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TextureDescriptor<'a> {
    alpha_mode: &'static str,
    color_space: &'static str,
    cook_key: &'a str,
    descriptor_version: &'static str,
    filter: &'static str,
    levels: [TextureLevel; 1],
    mipmaps: bool,
    pixels_per_meter: &'a RawValue,
    source_asset_id: &'a str,
    source_asset_version_id: &'a str,
    source_blob_hash: &'a str,
    source_metadata_hash: &'a str,
    source_size: ImageSize,
    wrap: &'static str,
}

#[derive(Serialize)]
struct TextureLevel {
    block: PixelBlock,
    level: u8,
    size: ImageSize,
}

struct PngFrame<'a> {
    size: ImageSize,
    interlaced: bool,
    color_profile: bool,
    idat: Vec<&'a [u8]>,
}

impl DecodedImage {
    pub fn block(&self) -> PixelBlock {
        PixelBlock {
            hash: content_hash(&self.pixels),
            bytes: self.pixels.len().to_string(),
        }
    }
}

pub fn content_hash(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => byte == b'4',
            19 => matches!(byte, b'8' | b'9' | b'a' | b'b'),
            _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
        })
}

fn is_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn finite_number(raw: &RawValue) -> Option<f64> {
    let number = raw.get().parse::<f64>().ok()?;
    number.is_finite().then_some(number)
}

fn check_block(
    actual: &[u8],
    expected_hash: &str,
    expected_len: &str,
    role: &str,
) -> Result<(), CookError> {
    let canonical_length = expected_len
        .parse::<u64>()
        .ok()
        .filter(|n| n.to_string() == expected_len);
    if !is_digest(expected_hash) || canonical_length.is_none() {
        return Err(CookError::new(
            "INVALID_SNAPSHOT_BINDING",
            format!("{role} hash or byte count"),
        ));
    }
    if canonical_length != Some(actual.len() as u64) || content_hash(actual) != expected_hash {
        return Err(CookError::new("HASH_MISMATCH", role));
    }
    Ok(())
}

fn invalid_png(detail: impl Into<String>) -> CookError {
    CookError::new("IMAGE_PNG_INVALID", detail)
}

fn unsupported(detail: impl Into<String>) -> CookError {
    CookError::new("IMAGE_PROCESSOR_UNAVAILABLE", detail)
}

fn png_u32(raw: &[u8]) -> u32 {
    u32::from_be_bytes(raw.try_into().expect("PNG 固定字段已检查长度"))
}

fn chunk_error(kind: &[u8; 4], reason: &str) -> CookError {
    invalid_png(format!("{} {reason}", String::from_utf8_lossy(kind)))
}

fn inspect_png(raw: &[u8], max_dimension: u32) -> Result<PngFrame<'_>, CookError> {
    let mut remaining = raw
        .strip_prefix(PNG_SIGNATURE)
        .ok_or_else(|| invalid_png("PNG signature"))?;
    let mut size = None;
    let mut idat = Vec::new();
    let mut data_ended = false;
    let mut color_profile = false;
    let mut interlaced = false;
    for index in 0..MAX_CHUNKS {
        let header = remaining
            .get(..8)
            .ok_or_else(|| invalid_png("truncated chunk header"))?;
        let length = png_u32(&header[..4]) as usize;
        let kind: &[u8; 4] = header[4..].try_into().expect("PNG 块头已检查长度");
        let encoded_size = length
            .checked_add(12)
            .ok_or_else(|| invalid_png("chunk length overflow"))?;
        let encoded = remaining
            .get(..encoded_size)
            .ok_or_else(|| chunk_error(kind, "exceeds input"))?;
        if length > 0x7fff_ffff
            || !kind.iter().all(u8::is_ascii_alphabetic)
            || !kind[2].is_ascii_uppercase()
        {
            return Err(chunk_error(kind, "invalid chunk format"));
        }
        let contents = &encoded[8..8 + length];
        let crc = png_u32(&encoded[8 + length..]);
        if crc32fast::hash(&encoded[4..8 + length]) != crc {
            return Err(chunk_error(kind, "CRC mismatch"));
        }
        remaining = &remaining[encoded_size..];
        if index == 0 && kind != b"IHDR" {
            return Err(invalid_png("IHDR must be first"));
        }
        match kind {
            b"IHDR" => {
                if index != 0 || contents.len() != 13 {
                    return Err(invalid_png("unexpected IHDR"));
                }
                let width = png_u32(&contents[..4]);
                let height = png_u32(&contents[4..8]);
                if width == 0 || height == 0 || width > 0x7fff_ffff || height > 0x7fff_ffff {
                    return Err(invalid_png("IHDR dimension outside PNG range"));
                }
                if contents[10..12] != [0, 0] || contents[12] > 1 {
                    return Err(invalid_png(
                        "invalid PNG compression, filter or interlace method",
                    ));
                }
                let known_format = match contents[9] {
                    0 => matches!(contents[8], 1 | 2 | 4 | 8 | 16),
                    2 | 4 | 6 => matches!(contents[8], 8 | 16),
                    3 => matches!(contents[8], 1 | 2 | 4 | 8),
                    _ => false,
                };
                if !known_format {
                    return Err(invalid_png("invalid IHDR color type or bit depth"));
                }
                if width > 16384
                    || height > 16384
                    || u64::from(width) * u64::from(height) > 16_777_216
                {
                    return Err(CookError::new(
                        "LIMIT_EXCEEDED",
                        "source image dimensions or pixels",
                    ));
                }
                if width > max_dimension || height > max_dimension {
                    return Err(unsupported(
                        "source requires resizing or exceeds target dimension",
                    ));
                }
                if contents[8..10] != [8, 6] {
                    return Err(unsupported("only 8-bit RGBA PNG is supported"));
                }
                size = Some(ImageSize { width, height });
                interlaced = contents[12] == 1;
            }
            b"acTL" | b"fcTL" | b"fdAT" => return Err(unsupported("animated PNG")),
            b"IDAT" => {
                if data_ended {
                    return Err(invalid_png("IDAT chunks must be contiguous"));
                }
                idat.push(contents);
            }
            b"IEND" => {
                if !contents.is_empty() || idat.is_empty() || !remaining.is_empty() {
                    return Err(invalid_png("invalid IEND, missing IDAT or trailing bytes"));
                }
                let size = size.ok_or_else(|| invalid_png("missing IHDR"))?;
                return Ok(PngFrame {
                    size,
                    interlaced,
                    color_profile,
                    idat,
                });
            }
            // 色彩由已核的作者 importSettings 解释，解码器不转换或解压嵌入 ICC。
            b"iCCP" | b"gAMA" | b"cHRM" => {
                color_profile = true;
                data_ended |= !idat.is_empty();
            }
            b"sRGB" | b"pHYs" | b"tIME" | b"tEXt" | b"zTXt" | b"iTXt" | b"sBIT" | b"bKGD"
            | b"PLTE" => {
                data_ended |= !idat.is_empty();
            }
            b"eXIf" | b"cICP" | b"mDCV" | b"cLLI" => {
                return Err(unsupported(format!(
                    "unsupported PNG metadata {}",
                    String::from_utf8_lossy(kind)
                )));
            }
            _ => {
                return Err(unsupported(format!(
                    "unsupported PNG chunk {}",
                    String::from_utf8_lossy(kind)
                )));
            }
        }
    }
    Err(CookError::new("LIMIT_EXCEEDED", "PNG chunk count"))
}

fn scanline_bytes(frame: &PngFrame<'_>) -> u64 {
    const ADAM7: [(u32, u32, u32, u32); 7] = [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ];
    let pass = |(x, y, stride_x, stride_y): (u32, u32, u32, u32)| {
        let width = frame.size.width.saturating_sub(x).div_ceil(stride_x);
        let height = frame.size.height.saturating_sub(y).div_ceil(stride_y);
        if width == 0 {
            0
        } else {
            u64::from((width * 4 + 1) * height)
        }
    };
    if frame.interlaced {
        ADAM7.into_iter().map(pass).sum()
    } else {
        pass((0, 0, 1, 1))
    }
}

fn verify_idat(frame: &PngFrame<'_>) -> Result<(), CookError> {
    // png 的高层解码允许部分 zlib 尾部异常。先流式核对流终止、Adler32 和实际扫描行字节数。
    let expected = scanline_bytes(frame);
    let mut decoder = Decompress::new(true);
    let mut buffer = [0; 8192];
    let mut feed = |bytes: &[u8]| {
        let before_in = decoder.total_in();
        let before_out = decoder.total_out();
        let status = decoder
            .decompress(bytes, &mut buffer, FlushDecompress::None)
            .map_err(|error| invalid_png(format!("IDAT zlib: {error}")))?;
        let consumed = (decoder.total_in() - before_in) as usize;
        if decoder.total_out() > expected {
            return Err(invalid_png("IDAT exceeds declared scanline size"));
        }
        if status != Status::StreamEnd && consumed == 0 && decoder.total_out() == before_out {
            return Err(invalid_png("truncated IDAT zlib stream"));
        }
        Ok((consumed, status == Status::StreamEnd))
    };
    let mut complete = false;
    for mut bytes in frame.idat.iter().copied() {
        while !bytes.is_empty() {
            if complete {
                return Err(invalid_png("trailing IDAT zlib bytes"));
            }
            let (consumed, done) = feed(bytes)?;
            bytes = &bytes[consumed..];
            complete = done;
        }
    }
    while !complete {
        complete = feed(&[])?.1;
    }
    if decoder.total_out() != expected {
        return Err(invalid_png("IDAT scanline size mismatch"));
    }
    Ok(())
}

fn decode_png(source: &[u8], size: ImageSize) -> Result<Vec<u8>, CookError> {
    // 尺寸已在逐块预检限制到 2048；RGBA 输出上限 16 MiB，整个解码预算低于 192 MiB。
    let byte_count = (size.width as usize) * (size.height as usize) * 4;
    let mut decoder = png::Decoder::new(Cursor::new(source));
    decoder.set_limits(png::Limits {
        bytes: DECODER_BUDGET,
    });
    decoder.set_transformations(png::Transformations::IDENTITY);
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.ignore_checksums(false);
    let mut reader = decoder.read_info().map_err(png_error)?;
    if reader.output_buffer_size() != Some(byte_count) {
        return Err(invalid_png("unexpected decoded size"));
    }
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(byte_count)
        .map_err(|_| CookError::new("LIMIT_EXCEEDED", "pixel allocation"))?;
    pixels.resize(byte_count, 0);
    let frame = reader.next_frame(&mut pixels).map_err(png_error)?;
    if frame.width != size.width
        || frame.height != size.height
        || frame.bit_depth != png::BitDepth::Eight
        || frame.color_type != png::ColorType::Rgba
        || frame.line_size != size.width as usize * 4
        || frame.buffer_size() != byte_count
    {
        return Err(invalid_png("decoded frame differs from IHDR"));
    }
    reader.finish().map_err(png_error)?;
    Ok(pixels)
}

fn png_error(error: png::DecodingError) -> CookError {
    match error {
        png::DecodingError::LimitsExceeded => {
            CookError::new("LIMIT_EXCEEDED", "PNG decoder budget")
        }
        other => invalid_png(other.to_string()),
    }
}

/// 输入必须是上游已绑定快照版本的原始字节；此函数核对绑定完整性。
pub fn decode_snapshot_png(
    binding: &SourceBinding,
    source: &[u8],
    metadata: &[u8],
) -> Result<DecodedImage, CookError> {
    if source.len() > MAX_SOURCE_BYTES || metadata.len() > MAX_METADATA_BYTES {
        return Err(CookError::new(
            "LIMIT_EXCEEDED",
            "snapshot block byte budget",
        ));
    }
    if !uuid(&binding.asset_id) || !uuid(&binding.asset_version_id) {
        return Err(CookError::new(
            "INVALID_SNAPSHOT_BINDING",
            "asset id or version",
        ));
    }
    if binding.media_type != "image/png" {
        return Err(unsupported("only image/png is supported"));
    }
    check_block(
        source,
        &binding.source_hash,
        &binding.source_bytes,
        "source block",
    )?;
    check_block(
        metadata,
        &binding.metadata_hash,
        &binding.metadata_bytes,
        "metadata block",
    )?;

    let metadata: Metadata<'_> = serde_json::from_slice(metadata)
        .map_err(|error| CookError::new("IMAGE_METADATA_INVALID", error.to_string()))?;
    let settings = metadata.import_settings;
    if metadata.asset_type != "image"
        || settings.settings_kind != "image.import"
        || settings.settings_version != 1
    {
        return Err(unsupported(
            "requires image.import version 1 with explicit nearest filtering",
        ));
    }
    let options: ImageOptions = serde_json::from_str(settings.values.get())
        .map_err(|error| CookError::new("IMAGE_METADATA_INVALID", error.to_string()))?;
    if options.color_space != ColorSpace::Srgb
        || options.alpha_mode != AlphaMode::Straight
        || options.filter != Filter::Nearest
        || options.wrap != Wrap::Clamp
        || options.mipmaps
        || options.compression != Compression::Lossless
    {
        return Err(unsupported(
            "requires srgb, straight alpha, nearest, clamp, no mips and lossless",
        ));
    }
    let ppm = finite_number(&options.pixels_per_meter)
        .ok_or_else(|| CookError::new("IMAGE_METADATA_INVALID", "pixelsPerMeter"))?;
    if !(0.000_001..=100_000.0).contains(&ppm)
        || options.max_dimension.is_some_and(|dimension| {
            !matches!(dimension, 256 | 512 | 1024 | 2048 | 4096 | 8192 | 16384)
        })
    {
        return Err(CookError::new(
            "IMAGE_METADATA_INVALID",
            "pixelsPerMeter or maxDimension",
        ));
    }
    let max_dimension = options
        .max_dimension
        .unwrap_or(MAX_DIMENSION)
        .min(MAX_DIMENSION);
    let frame = inspect_png(source, max_dimension)?;
    verify_idat(&frame)?;
    let pixels = decode_png(source, frame.size)?;
    Ok(DecodedImage {
        size: frame.size,
        pixels,
        diagnostics: if frame.color_profile {
            vec!["IMAGE_COLOR_PROFILE_NOT_APPLIED"]
        } else {
            Vec::new()
        },
        max_dimension: options.max_dimension,
        pixels_per_meter: options.pixels_per_meter,
    })
}

/// 像素和描述符只从同一固定快照的素材、元数据与 Settings2 生成。
/// library 调用方预先验证安装清单中的实际 cookerBuild/profileHash，此处验证形状及固定块的字节。
pub fn cook_snapshot_png(
    request: &CookRequest,
    source: &[u8],
    metadata: &[u8],
    settings: &[u8],
) -> Result<CookedTexture, CookError> {
    if !is_digest(&request.cooker_build) || !is_digest(&request.profile_hash) {
        return Err(CookError::new(
            "INVALID_COOK_BINDING",
            "cookerBuild or profileHash",
        ));
    }
    let settings_binding = &request.settings;
    if !uuid(&settings_binding.document_id)
        || !uuid(&settings_binding.document_version_id)
        || settings_binding.schema_version != 2
    {
        return Err(CookError::new(
            "INVALID_SNAPSHOT_BINDING",
            "project.settings version 2",
        ));
    }
    if settings.len() > MAX_METADATA_BYTES {
        return Err(CookError::new(
            "LIMIT_EXCEEDED",
            "settings block byte budget",
        ));
    }
    check_block(
        settings,
        &settings_binding.hash,
        &settings_binding.bytes,
        "settings block",
    )?;
    let project_settings: ProjectSettings<'_> = serde_json::from_slice(settings)
        .map_err(|error| CookError::new("IMAGE_SETTINGS_INVALID", error.to_string()))?;
    let units = finite_number(project_settings.units_per_meter)
        .filter(|number| *number > 0.0 && *number <= 100_000.0)
        .ok_or_else(|| CookError::new("IMAGE_SETTINGS_INVALID", "unitsPerMeter"))?;

    let image = decode_snapshot_png(&request.source, source, metadata)?;
    let ppm = finite_number(&image.pixels_per_meter)
        .ok_or_else(|| CookError::new("IMAGE_METADATA_INVALID", "pixelsPerMeter"))?;
    let identity = &request.source;
    let mut preimage = json!({
        "recipeVersion": "gg-image-rgba8-1",
        "cookerBuild": request.cooker_build,
        "sourceVersion": identity.asset_version_id,
        "sourceHash": identity.source_hash,
        "metadataHash": identity.metadata_hash,
        "dependencyHashes": [{"id": settings_binding.document_id, "hash": settings_binding.hash}],
        "profileHash": request.profile_hash,
        "options": {
            "variant": "png-rgba8-whole-noresize-1",
            "unitsPerMeterF64BE": format!("{:016x}", units.to_bits()),
            "importSettings": {"settingsKind": "image.import", "settingsVersion": 1, "values": {
                "alphaMode": "straight", "colorSpace": "srgb", "compression": "lossless",
                "filter": "nearest", "maxDimension": image.max_dimension, "mipmaps": false,
                "pixelsPerMeterF64BE": format!("{:016x}", ppm.to_bits()), "wrap": "clamp",
            }},
        },
    });
    preimage.sort_all_objects();
    let cook_key_preimage = json_bytes(&preimage)?;
    let cook_key = content_hash(&cook_key_preimage);

    let block = image.block();
    let descriptor = json_bytes(&TextureDescriptor {
        alpha_mode: "straight",
        color_space: "srgb",
        cook_key: &cook_key,
        descriptor_version: "gg-texture-rgba8-1",
        filter: "nearest",
        levels: [TextureLevel {
            block,
            level: 0,
            size: image.size,
        }],
        mipmaps: false,
        pixels_per_meter: &image.pixels_per_meter,
        source_asset_id: &identity.asset_id,
        source_asset_version_id: &identity.asset_version_id,
        source_blob_hash: &identity.source_hash,
        source_metadata_hash: &identity.metadata_hash,
        source_size: image.size,
        wrap: "clamp",
    })?;
    let texture_key = content_hash(&descriptor);
    Ok(CookedTexture {
        image,
        cook_key,
        cook_key_preimage,
        texture_key,
        descriptor,
    })
}

fn json_bytes(value: &impl Serialize) -> Result<Vec<u8>, CookError> {
    serde_json::to_vec(value)
        .map_err(|error| CookError::new("IMAGE_DESCRIPTOR_INVALID", error.to_string()))
}
