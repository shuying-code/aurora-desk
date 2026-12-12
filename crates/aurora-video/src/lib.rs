//! Optional desktop H.264 using hardware codecs exposed by FFmpeg.

use std::{
    collections::{HashMap, HashSet},
    env,
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex, OnceLock},
    thread,
    time::Duration,
};

use anyhow::{anyhow, bail, Context, Result};
use aurora_proto::MAX_FRAME_BYTES;

mod gpu;
pub use gpu::{Gpu, GpuVendor};

/// GPUs attached to this machine, cached from the first call.
///
/// Both ends of a session share the list: the host adapts its encoder to the
/// adapter behind the captured display, and the client orders its hardware
/// decoders by the GPUs actually present.
pub fn gpus() -> &'static [Gpu] {
    static GPUS: OnceLock<Vec<Gpu>> = OnceLock::new();
    GPUS.get_or_init(|| {
        let gpus = gpu::enumerate();
        log::info!("detected {} GPU(s)", gpus.len());
        for gpu in &gpus {
            log::info!("GPU: {gpu}");
        }
        gpus
    })
}

const MAX_PIXELS: usize = 3840 * 4320;
const MIN_BITRATE: u64 = 400_000;
/// Ceiling for the quality-derived H.264 bitrate. The historical 20 Mbps cap
/// starved 4K original-quality frames and kept the link congested; 27 Mbps
/// fits a 30 Mbps uplink after TLS/WebSocket framing, and can be raised via
/// `AURORA_H264_MAX_BITRATE` (bits per second) as bandwidth grows.
const DEFAULT_MAX_BITRATE: u64 = 27_000_000;
const START_TIMEOUT: Duration = Duration::from_secs(2);
const FRAME_TIMEOUT: Duration = Duration::from_millis(350);
const PREROLL_DRAIN: Duration = Duration::from_millis(80);

/// Find FFmpeg without searching the current working directory.
pub fn ffmpeg_path() -> Option<PathBuf> {
    if !cfg!(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos"
    )) {
        return None;
    }
    if let Some(value) = env::var_os("AURORA_FFMPEG") {
        if value == "off" {
            return None;
        }
        let path = PathBuf::from(value);
        return (path.is_absolute() && path.is_file()).then_some(path);
    }
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(name)).filter(|path| path.is_file()))
        .or_else(|| {
            env::split_paths(&env::var_os("PATH")?)
                .filter(|path| path.is_absolute())
                .map(|directory| directory.join(name))
                .find(|file| file.is_file())
        })
}

fn max_bitrate() -> u64 {
    static CAP: OnceLock<u64> = OnceLock::new();
    *CAP.get_or_init(|| {
        env::var("AURORA_H264_MAX_BITRATE")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value >= MIN_BITRATE)
            .unwrap_or(DEFAULT_MAX_BITRATE)
    })
}

fn raw_size(width: u32, height: u32) -> Result<usize> {
    if !(2..=3840).contains(&width) || !(2..=4320).contains(&height) {
        bail!("unsupported H.264 dimensions {width}x{height}");
    }
    Ok(width as usize * height as usize * 4)
}

fn ffmpeg(path: &Path) -> Command {
    let mut command = Command::new(path);
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-filter_threads",
        "1",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

struct Pipe<I> {
    child: Child,
    input: mpsc::SyncSender<I>,
    output: mpsc::Receiver<io::Result<Vec<u8>>>,
    pending: Option<usize>,
}

impl<I: Clone + Send + 'static> Pipe<I> {
    fn new(
        command: &mut Command,
        write: impl FnMut(&mut dyn Write, I) -> io::Result<()> + Send + 'static,
        mut read: impl FnMut(&mut dyn Read) -> io::Result<Vec<u8>> + Send + 'static,
    ) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("launching FFmpeg")?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        let (input, submitted) = mpsc::sync_channel(4);
        let (completed, output) = mpsc::sync_channel(4);
        let pipe = Self {
            child,
            input,
            output,
            pending: None,
        };
        let mut write = write;
        thread::Builder::new()
            .name("aurora-video-input".into())
            .spawn(move || {
                while let Ok(frame) = submitted.recv() {
                    if write(&mut stdin, frame).is_err() || stdin.flush().is_err() {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("aurora-video-output".into())
            .spawn(move || loop {
                let packet = read(&mut stdout);
                let failed = packet.is_err();
                if completed.send(packet).is_err() || failed {
                    break;
                }
            })?;
        Ok(pipe)
    }

    fn process(&mut self, frame: I, preroll: usize) -> Result<Vec<u8>> {
        let startup = self.pending.is_none();
        // Some hardware transforms hold several inputs when starting. Feed
        // copies of the first frame so that even a static desktop can start.
        let count = self.pending.map_or(preroll, |pending| pending + 1);
        for _ in 0..count {
            self.input
                .try_send(frame.clone())
                .map_err(|_| anyhow!("FFmpeg input queue stopped"))?;
        }
        let mut packet = self.output.recv_timeout(if startup {
            START_TIMEOUT
        } else {
            FRAME_TIMEOUT
        })??;
        for remaining in (0..count - 1).rev() {
            match self.output.recv_timeout(if startup {
                PREROLL_DRAIN
            } else {
                FRAME_TIMEOUT
            }) {
                Ok(result) => packet = result?,
                Err(mpsc::RecvTimeoutError::Timeout) if startup => {
                    self.pending = Some(remaining + 1);
                    return Ok(packet);
                }
                Err(error) => return Err(error.into()),
            }
        }
        self.pending.get_or_insert(0);
        Ok(packet)
    }
}

impl<I> Drop for Pipe<I> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const NVENC: (&str, &[&str]) = (
    "h264_nvenc",
    &[
        "-preset",
        "p1",
        "-tune",
        "ull",
        "-zerolatency",
        "1",
        "-delay",
        "0",
        "-rc-lookahead",
        "0",
        "-profile:v",
        "baseline",
    ],
);
const QSV: (&str, &[&str]) = (
    "h264_qsv",
    &[
        "-preset",
        "veryfast",
        "-async_depth",
        "1",
        "-forced_idr",
        "1",
        "-idr_interval",
        "0",
        "-look_ahead",
        "0",
        "-profile:v",
        "baseline",
    ],
);
const AMF: (&str, &[&str]) = (
    "h264_amf",
    &[
        "-usage",
        "ultralowlatency",
        "-quality",
        "speed",
        "-profile:v",
        "baseline",
    ],
);
const MEDIA_FOUNDATION: (&str, &[&str]) = (
    "h264_mf",
    &[
        "-hw_encoding",
        "1",
        "-scenario",
        "display_remoting",
        "-profile:v",
        "66",
    ],
);
const VIDEO_TOOLBOX: (&str, &[&str]) = (
    "h264_videotoolbox",
    &["-realtime", "1", "-allow_sw", "0", "-profile:v", "baseline"],
);
const VAAPI: (&str, &[&str]) = (
    "h264_vaapi",
    &["-async_depth", "1", "-profile:v", "constrained_baseline"],
);
/// Video4Linux2 mem2mem encoder: Raspberry Pi, i.MX, Allwinner and many
/// other ARM single-board computers expose their H.264 block through V4L2.
/// It is the most common hardware path on low-end and "old" Linux devices.
const V4L2M2M: (&str, &[&str]) = ("h264_v4l2m2m", &[]);
/// Rockchip MPP encoder (RK3399, RK3588 and friends). Kept after the more
/// portable backends so it only runs on boards that actually ship it.
const RKMPP: (&str, &[&str]) = ("h264_rkmpp", &[]);
/// Legacy OpenMAX encoder for the original Raspberry Pi firmware. Modern
/// FFmpeg builds usually omit it, so it is a last-resort compatibility path.
const OMX: (&str, &[&str]) = ("h264_omx", &[]);

/// A hardware encoder backend after GPU adaptation.
///
/// `device: Some((option, index))` requests an explicit adapter (for example
/// `-device 2` for `h264_amf`) and is only applied when the running FFmpeg
/// actually supports that option, so older builds silently keep their
/// default device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncoderBackend {
    pub codec_name: &'static str,
    pub options: &'static [&'static str],
    pub device: Option<(&'static str, u32)>,
}

fn backend(
    codec: (&'static str, &'static [&'static str]),
    device: Option<(&'static str, u32)>,
) -> EncoderBackend {
    EncoderBackend {
        codec_name: codec.0,
        options: codec.1,
        device,
    }
}

/// GPUs ranked by adaptation preference: the primary display adapter first,
/// then other display adapters, then headless adapters in platform order.
fn ranked_gpus(gpus: &[Gpu]) -> Vec<&Gpu> {
    let mut ranked: Vec<&Gpu> = gpus
        .iter()
        .filter(|gpu| {
            matches!(
                gpu.vendor,
                GpuVendor::Amd | GpuVendor::Nvidia | GpuVendor::Intel
            )
        })
        .collect();
    ranked.sort_by_key(|gpu| (!gpu.primary, !gpu.has_display, gpu.index));
    ranked
}

/// Windows encoder plan. Vendor backends for the enumerated GPUs come first
/// (with explicit adapter selection when a GPU is displaced), the untouched
/// vendor backends follow as fallbacks, and Media Foundation stays last.
/// An empty enumeration keeps the historical order.
fn windows_encoder_backends(gpus: &[Gpu]) -> Vec<EncoderBackend> {
    let canonical = [QSV, NVENC, AMF];
    let mut added = [false; 3];
    let mut plan = Vec::new();
    let mut nvidia_rank = 0u32;
    for gpu in ranked_gpus(gpus) {
        match gpu.vendor {
            GpuVendor::Intel => {
                added[0] = true;
                let device = (gpu.index > 0).then_some(("device", gpu.index));
                plan.push(backend(QSV, device));
            }
            GpuVendor::Nvidia => {
                added[1] = true;
                // `-gpu` numbers NVIDIA cards among themselves; the first one
                // is the default so only later ranks need an explicit index.
                let device = (nvidia_rank > 0).then_some(("gpu", nvidia_rank));
                nvidia_rank += 1;
                plan.push(backend(NVENC, device));
            }
            GpuVendor::Amd => {
                added[2] = true;
                let device = (gpu.index > 0).then_some(("device", gpu.index));
                plan.push(backend(AMF, device));
            }
            _ => {}
        }
    }
    for (slot, codec) in canonical.into_iter().enumerate() {
        if !added[slot] {
            plan.push(backend(codec, None));
        }
    }
    plan.push(backend(MEDIA_FOUNDATION, None));
    plan
}

/// Linux encoder plan. VAAPI is first for AMD and Intel desktops because it
/// covers both through the DRM render nodes; NVENC moves ahead when an
/// NVIDIA card owns the display. The ARM/embedded paths stay at the end.
fn linux_encoder_backends(gpus: &[Gpu]) -> Vec<EncoderBackend> {
    let ranked = ranked_gpus(gpus);
    let primary = ranked.first().map(|gpu| gpu.vendor);
    let mut plan = Vec::new();
    if primary == Some(GpuVendor::Nvidia) {
        plan.push(backend(NVENC, None));
    }
    plan.push(backend(VAAPI, None));
    if primary != Some(GpuVendor::Nvidia) {
        plan.push(backend(NVENC, None));
    }
    plan.push(backend(QSV, None));
    plan.push(backend(AMF, None));
    plan.push(backend(V4L2M2M, None));
    plan.push(backend(RKMPP, None));
    plan.push(backend(OMX, None));
    plan
}

/// Hardware encoder backends in the probe order adapted to the given GPUs.
///
/// Every entry is attempted until one can actually encode the first frame,
/// so an unavailable codec only costs a failed FFmpeg launch and never
/// changes the negotiated codec.
pub fn encoder_backends(gpus: &[Gpu]) -> Vec<EncoderBackend> {
    if cfg!(windows) {
        windows_encoder_backends(gpus)
    } else if cfg!(target_os = "macos") {
        vec![backend(VIDEO_TOOLBOX, None)]
    } else {
        linux_encoder_backends(gpus)
    }
}

type EncoderOptionNames = Option<HashSet<String>>;

/// Cached option names reported by `ffmpeg -h encoder=...`; `None` records
/// that the encoder (or the lookup itself) failed.
static ENCODER_OPTIONS: OnceLock<Mutex<HashMap<&'static str, EncoderOptionNames>>> =
    OnceLock::new();

fn read_encoder_options(path: &Path, codec: &str) -> Option<HashSet<String>> {
    let mut command = ffmpeg(path);
    command
        .arg("-h")
        .arg(format!("encoder={codec}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(parse_option_names(&String::from_utf8_lossy(&output.stdout)))
}

/// Option names parsed from `ffmpeg -h encoder=...` output. Every entry in
/// the `AVOptions` section looks like `  -name <type> ...`, and option names
/// are lowercase alphanumeric identifiers.
fn parse_option_names(stdout: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for line in stdout.lines() {
        let Some(rest) = line.trim_start().strip_prefix('-') else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
            .collect();
        if !name.is_empty() {
            names.insert(name);
        }
    }
    names
}

fn encoder_option_names(path: &Path, codec: &'static str) -> Option<HashSet<String>> {
    let cache = ENCODER_OPTIONS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(names) = guard.get(codec) {
        return names.clone();
    }
    let names = read_encoder_options(path, codec);
    guard.insert(codec, names.clone());
    names
}

/// True when the running FFmpeg accepts the named option for this codec.
fn supports_encoder_option(path: &Path, codec: &'static str, option: &'static str) -> bool {
    encoder_option_names(path, codec).is_some_and(|names| names.contains(option))
}

pub struct Encoder<T: AsRef<[u8]> + Send + Sync + 'static> {
    pipe: Pipe<Arc<T>>,
    pub codec_name: &'static str,
    pub width: u32,
    pub height: u32,
}

impl<T: AsRef<[u8]> + Send + Sync + 'static> Encoder<T> {
    pub fn open(
        path: &Path,
        width: u32,
        height: u32,
        quality: u8,
        first: Arc<T>,
    ) -> Result<(Self, Vec<u8>)> {
        let input_len = raw_size(width, height)?;
        if first.as_ref().as_ref().len() != input_len {
            bail!("invalid encoder input size");
        }
        let gpus = gpus();
        let backends = encoder_backends(gpus);
        let mut last_error = None;
        for backend in &backends {
            let codec_name = backend.codec_name;
            match Self::start(path, width, height, quality, backend, gpus)
                .and_then(|mut encoder| Ok((encoder.encode(first.clone())?, encoder)))
            {
                Ok((packet, encoder)) => {
                    log::info!(
                        "H.264 hardware encoder: {codec_name} {}x{}",
                        encoder.width,
                        encoder.height
                    );
                    return Ok((encoder, packet));
                }
                Err(error) => {
                    log::debug!("H.264 encoder {codec_name} unavailable: {error:#}");
                    last_error = Some(error);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("no hardware encoder")))
    }

    fn start(
        path: &Path,
        width: u32,
        height: u32,
        quality: u8,
        backend: &EncoderBackend,
        gpus: &[Gpu],
    ) -> Result<Self> {
        let codec_name = backend.codec_name;
        let mut command = ffmpeg(path);
        if codec_name == "h264_vaapi" {
            command
                .arg("-vaapi_device")
                .arg(vaapi_device(gpus).context("VAAPI render node unavailable")?);
        }
        let size = format!("{width}x{height}");
        let bitrate = (u64::from(width) * u64::from(height) * u64::from(quality.clamp(20, 92))
            / 24)
            .clamp(MIN_BITRATE, max_bitrate());
        let vf = if codec_name == "h264_vaapi" {
            "crop=trunc(iw/2)*2:trunc(ih/2)*2,format=nv12,hwupload"
        } else {
            "crop=trunc(iw/2)*2:trunc(ih/2)*2,format=nv12"
        };
        command
            .args([
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgba",
                "-video_size",
                &size,
                "-framerate",
                "60",
                "-i",
                "pipe:0",
                "-an",
                "-vf",
                vf,
                "-c:v",
            ])
            .arg(codec_name);
        if let Some((option_name, adapter)) = backend.device {
            if adapter > 0 && supports_encoder_option(path, codec_name, option_name) {
                let mut option = String::from("-");
                option.push_str(option_name);
                command.arg(option).arg(adapter.to_string());
            }
        }
        command
            .args([
                "-threads",
                "1",
                "-g",
                "1",
                "-bf",
                "0",
                "-flags",
                "+low_delay",
            ])
            .arg("-b:v")
            .arg(bitrate.to_string());
        // 输入默认标注 60 fps，宿主也可能在 30/120 fps 下喂帧；没有
        // `maxrate`/`bufsize` 时部分硬件编码器按名义帧率线性放大每帧
        // 预算，实际码流成倍超出链路。编码器支持时补上硬上限。
        if supports_encoder_option(path, codec_name, "maxrate") {
            command
                .arg("-maxrate")
                .arg(bitrate.to_string())
                .arg("-bufsize")
                .arg((bitrate / 2).max(MIN_BITRATE).to_string());
        }
        command.args(backend.options).args([
            "-bsf:v",
            "dump_extra=freq=keyframe",
            "-fps_mode",
            "passthrough",
            "-f",
            "avi",
            "-flush_packets",
            "1",
            "pipe:1",
        ]);
        let mut started = false;
        let pipe = Pipe::new(
            &mut command,
            |input, rgba: Arc<T>| input.write_all(rgba.as_ref().as_ref()),
            move |output| read_avi_packet(output, &mut started),
        )?;
        Ok(Self {
            pipe,
            codec_name,
            width: width & !1,
            height: height & !1,
        })
    }

    pub fn encode(&mut self, rgba: Arc<T>) -> Result<Vec<u8>> {
        let packet = self.pipe.process(rgba, 4)?;
        let mut types = 0_u32;
        for bytes in packet.windows(4).filter(|bytes| bytes[..3] == [0, 0, 1]) {
            types |= 1 << (bytes[3] & 31);
        }
        const REQUIRED: u32 = (1 << 5) | (1 << 7) | (1 << 8);
        if types & REQUIRED != REQUIRED {
            bail!("hardware encoder returned a frame without IDR, SPS or PPS");
        }
        Ok(packet)
    }
}

fn read_avi_packet(read: &mut dyn Read, started: &mut bool) -> io::Result<Vec<u8>> {
    fn invalid() -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, "unexpected AVI stream")
    }
    if !*started {
        let mut header = [0; 12];
        read.read_exact(&mut header)?;
        if &header[..4] != b"RIFF" || &header[8..] != b"AVI " {
            return Err(invalid());
        }
    }
    loop {
        let mut header = [0; 8];
        read.read_exact(&mut header)?;
        let mut len = u32::from_le_bytes(header[4..].try_into().expect("four bytes")) as usize;
        let pad = len % 2;
        if &header[..4] == b"LIST" {
            let mut kind = [0; 4];
            read.read_exact(&mut kind)?;
            if &kind == b"movi" {
                *started = true;
                continue;
            }
            len = len.checked_sub(4).ok_or_else(invalid)?;
        }
        if len > MAX_FRAME_BYTES {
            return Err(invalid());
        }
        if *started && &header[..4] == b"00dc" && len > 0 {
            let mut data = vec![0; len];
            read.read_exact(&mut data)?;
            if pad != 0 {
                read.read_exact(&mut [0])?;
            }
            return Ok(data);
        }
        let skipped = io::copy(&mut read.take((len + pad) as u64), &mut io::sink())?;
        if skipped != (len + pad) as u64 {
            return Err(invalid());
        }
    }
}

/// DRM render node for VAAPI, preferring the node that belongs to the
/// primary display GPU so multi-GPU desktops encode on the adapter that
/// produced the captured frame instead of copying across devices.
fn vaapi_device(_gpus: &[Gpu]) -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    for gpu in ranked_gpus(_gpus) {
        if let Some(node) = gpu::render_node(gpu.index) {
            return Some(node);
        }
    }
    std::fs::read_dir("/dev/dri")
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        .map(|entry| entry.path())
        .min()
}

type DecodeBackend = (&'static str, &'static str);

/// Hardware decode accelerators in the probe order adapted to the given
/// GPUs. The vendor-neutral D3D accelerators stay first because they cover
/// every vendor through the Windows display stack; the vendor-specific
/// `qsv`/`cuda` entries move ahead of `d3d12va` when the matching GPU is
/// actually present. An empty enumeration keeps the historical order.
pub fn decoder_backends(gpus: &[Gpu]) -> Vec<DecodeBackend> {
    if cfg!(windows) {
        let ranked = ranked_gpus(gpus);
        let has_intel = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Intel);
        let has_nvidia = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Nvidia);
        let mut plan = vec![("d3d11va", "d3d11"), ("dxva2", "dxva2_vld")];
        if has_intel {
            plan.push(("qsv", "qsv"));
        }
        if has_nvidia {
            plan.push(("cuda", "cuda"));
        }
        plan.push(("d3d12va", "d3d12"));
        if !has_intel {
            plan.push(("qsv", "qsv"));
        }
        if !has_nvidia {
            plan.push(("cuda", "cuda"));
        }
        plan
    } else if cfg!(target_os = "macos") {
        vec![("videotoolbox", "videotoolbox_vld")]
    } else {
        let ranked = ranked_gpus(gpus);
        let has_intel = ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Intel);
        let mut plan = vec![
            ("vaapi", "vaapi"),
            ("cuda", "cuda"),
            ("qsv", "qsv"),
            ("v4l2m2m", "drm_prime"),
        ];
        if has_intel {
            plan.swap(1, 2);
        }
        plan
    }
}

pub struct Decoder {
    pipe: Pipe<Arc<Vec<u8>>>,
    pub width: u32,
    pub height: u32,
}

impl Decoder {
    pub fn open(
        path: &Path,
        width: u32,
        height: u32,
        first: Arc<Vec<u8>>,
    ) -> Result<(Self, Vec<u8>)> {
        let raw_bytes = raw_size(width, height)?;
        let gpus = gpus();
        let backends = decoder_backends(gpus);
        let mut last_error = None;
        for (accelerator, format) in backends {
            match Self::start(path, width, height, raw_bytes, accelerator, format, gpus)
                .and_then(|mut decoder| Ok((decoder.decode(first.clone())?, decoder)))
            {
                Ok((pixels, decoder)) => {
                    log::info!("H.264 hardware decoder: {accelerator} {width}x{height}");
                    return Ok((decoder, pixels));
                }
                Err(error) => {
                    log::debug!("H.264 decoder {accelerator} unavailable: {error:#}");
                    last_error = Some(error);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("no hardware decoder")))
    }

    fn start(
        path: &Path,
        width: u32,
        height: u32,
        raw_bytes: usize,
        accelerator: &str,
        format: &str,
        gpus: &[Gpu],
    ) -> Result<Self> {
        let mut command = ffmpeg(path);
        command.args([
            "-nofind_stream_info",
            "-fflags",
            "+noparse+nofillin",
            "-hwaccel",
            accelerator,
            "-hwaccel_output_format",
            format,
        ]);
        if accelerator == "vaapi" {
            command
                .arg("-hwaccel_device")
                .arg(vaapi_device(gpus).context("VAAPI render node unavailable")?);
        }
        // Explicitly download the named GPU format. If FFmpeg silently falls
        // back to software decoding, hwdownload rejects it.
        let filter = format!("hwdownload,format=nv12,scale={width}:{height},format=rgba");
        command.args([
            "-f",
            "avi",
            "-threads",
            "1",
            "-flags",
            "+low_delay",
            "-max_pixels",
            &MAX_PIXELS.to_string(),
            "-i",
            "pipe:0",
            "-map",
            "0:v:0",
            "-an",
            "-vf",
            &filter,
            "-pix_fmt",
            "rgba",
            "-threads",
            "1",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "-flush_packets",
            "1",
            "pipe:1",
        ]);
        let mut header = Some(avi_header(width, height));
        let pipe = Pipe::new(
            &mut command,
            move |input, packet: Arc<Vec<u8>>| {
                if let Some(header) = header.take() {
                    input.write_all(&header)?;
                }
                input.write_all(b"00dc")?;
                input.write_all(&(packet.len() as u32).to_le_bytes())?;
                input.write_all(&packet)?;
                if packet.len() % 2 != 0 {
                    input.write_all(&[0])?;
                }
                Ok(())
            },
            move |output| {
                let mut pixels = vec![0; raw_bytes];
                output.read_exact(&mut pixels)?;
                Ok(pixels)
            },
        )?;
        Ok(Self {
            pipe,
            width,
            height,
        })
    }

    pub fn decode(&mut self, packet: Arc<Vec<u8>>) -> Result<Vec<u8>> {
        if packet.is_empty() || packet.len() > MAX_FRAME_BYTES {
            bail!("invalid H.264 packet size");
        }
        self.pipe.process(packet, 2)
    }
}

/// A minimal streaming RIFF AVI header for the local FFmpeg pipe. The wire
/// contains Annex B access units only. AVI provides explicit packet boundaries
/// so the H.264 demuxer does not need to wait for the following frame.
fn avi_header(width: u32, height: u32) -> Vec<u8> {
    fn number(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(tag);
        number(out, payload.len() as u32);
        out.extend_from_slice(payload);
    }
    let mut main = Vec::from(*b"hdrl");
    let mut avi = Vec::new();
    for value in [33_333, 0, 0, 0, 0, 0, 1, 0, width, height, 0, 0, 0, 0] {
        number(&mut avi, value);
    }
    chunk(&mut main, b"avih", &avi);
    let mut stream = Vec::from(*b"strl");
    let mut video = Vec::from(*b"vidsH264");
    for value in [0, 0, 0, 1, 30, 0, 0, 0, u32::MAX, 0, 0, 0] {
        number(&mut video, value);
    }
    chunk(&mut stream, b"strh", &video);
    let mut bitmap = Vec::new();
    for value in [
        40,
        width,
        height,
        1 | 24 << 16,
        u32::from_le_bytes(*b"H264"),
        0,
        0,
        0,
        0,
        0,
    ] {
        number(&mut bitmap, value);
    }
    chunk(&mut stream, b"strf", &bitmap);
    chunk(&mut main, b"LIST", &stream);
    let mut header = Vec::from(*b"RIFF\xff\xff\xff\xffAVI ");
    chunk(&mut header, b"LIST", &main);
    header.extend_from_slice(b"LIST\xff\xff\xff\xffmovi");
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_gpu(vendor: GpuVendor, index: u32, has_display: bool, primary: bool) -> Gpu {
        Gpu {
            vendor,
            name: format!("gpu {index}"),
            index,
            has_display,
            primary,
        }
    }

    #[test]
    fn backend_lists_are_nonempty_and_prefer_hardware() {
        let encoders = encoder_backends(&[]);
        let decoders = decoder_backends(&[]);
        assert!(!encoders.is_empty(), "every platform must try an encoder");
        assert!(!decoders.is_empty(), "every platform must try a decoder");
        // A hardware codec name is always the first element of an encoder
        // entry and the accelerator of a decoder entry.
        assert!(encoders
            .iter()
            .all(|backend| backend.codec_name.starts_with("h264_")));
        assert!(decoders.iter().all(|(accel, _)| !accel.is_empty()));
    }

    #[test]
    fn linux_backends_cover_arm_and_embedded_encoders() {
        if cfg!(target_os = "linux") {
            let names: Vec<&str> = encoder_backends(&[])
                .iter()
                .map(|backend| backend.codec_name)
                .collect();
            assert!(names.contains(&"h264_vaapi"));
            assert!(names.contains(&"h264_nvenc"));
            assert!(names.contains(&"h264_v4l2m2m"));
            assert!(names.contains(&"h264_rkmpp"));
            assert!(names.contains(&"h264_omx"));
        }
    }

    #[test]
    fn decoder_backends_cover_intel_nvidia_and_arm() {
        let accels: Vec<&str> = decoder_backends(&[])
            .iter()
            .map(|(accel, _)| *accel)
            .collect();
        if cfg!(windows) {
            assert!(accels.contains(&"d3d11va"));
            assert!(accels.contains(&"qsv"));
            assert!(accels.contains(&"cuda"));
        } else if cfg!(target_os = "linux") {
            assert!(accels.contains(&"vaapi"));
            assert!(accels.contains(&"qsv"));
            assert!(accels.contains(&"cuda"));
            assert!(accels.contains(&"v4l2m2m"));
        }
    }

    #[test]
    fn windows_encoder_plan_prefers_the_primary_gpu_vendor() {
        let gpus = vec![
            test_gpu(GpuVendor::Other, 0, true, false),
            test_gpu(GpuVendor::Amd, 1, true, true),
        ];
        let plan = windows_encoder_backends(&gpus);
        let names: Vec<&str> = plan.iter().map(|backend| backend.codec_name).collect();
        assert_eq!(names, ["h264_amf", "h264_qsv", "h264_nvenc", "h264_mf"]);
        assert_eq!(plan[0].device, Some(("device", 1)));
    }

    #[test]
    fn displaced_amd_gpu_gets_an_adapter_option() {
        let gpus = vec![
            test_gpu(GpuVendor::Intel, 0, true, true),
            test_gpu(GpuVendor::Amd, 2, false, false),
        ];
        let plan = windows_encoder_backends(&gpus);
        let amd = plan
            .iter()
            .find(|backend| backend.codec_name == "h264_amf")
            .unwrap();
        assert_eq!(amd.device, Some(("device", 2)));
    }

    #[test]
    fn encoder_plan_without_gpus_keeps_canonical_order() {
        let names: Vec<&str> = windows_encoder_backends(&[])
            .iter()
            .map(|backend| backend.codec_name)
            .collect();
        assert_eq!(names, ["h264_qsv", "h264_nvenc", "h264_amf", "h264_mf"]);
    }

    #[test]
    fn linux_plan_promotes_nvenc_when_nvidia_owns_the_display() {
        let gpus = vec![test_gpu(GpuVendor::Nvidia, 0, true, true)];
        let names: Vec<&str> = linux_encoder_backends(&gpus)
            .iter()
            .map(|backend| backend.codec_name)
            .collect();
        assert_eq!(names[0], "h264_nvenc");
        assert_eq!(names[1], "h264_vaapi");
    }

    #[test]
    fn ranked_gpus_put_display_adapters_first() {
        let gpus = vec![
            test_gpu(GpuVendor::Amd, 2, false, false),
            test_gpu(GpuVendor::Other, 0, true, false),
            test_gpu(GpuVendor::Amd, 1, true, true),
        ];
        let ranked = ranked_gpus(&gpus);
        assert_eq!(ranked[0].index, 1, "primary display adapter wins");
        assert_eq!(ranked[1].index, 2, "other vendor GPUs follow in order");
        assert!(!ranked.iter().any(|gpu| gpu.vendor == GpuVendor::Other));
    }

    #[test]
    fn encoder_help_parses_avoptions() {
        let help = "\
Encoder h264_amf [AMD AMF H.264 / AVC]:
    General capabilities: dr1 delay hardware
    Threading capabilities: none
h264_amf AVOptions:
  -usage             <int>        E..V...... Set the encoding usage (from 0 to 3)
  -quality           <int>        E..V...... Set the encoding quality (from 0 to 10)
  -device            <int>        E..V...... D3D11 adapter index (default 0)
";
        let names = parse_option_names(help);
        assert!(names.contains("usage"));
        assert!(names.contains("quality"));
        assert!(names.contains("device"));
        assert!(!names.contains("capabilities"));
    }

    #[cfg(windows)]
    #[test]
    fn decoder_plan_promotes_matching_vendor_before_d3d12va() {
        let gpus = vec![test_gpu(GpuVendor::Nvidia, 0, true, true)];
        let backends = decoder_backends(&gpus);
        let cuda = backends
            .iter()
            .position(|(accel, _)| *accel == "cuda")
            .unwrap();
        let d3d12 = backends
            .iter()
            .position(|(accel, _)| *accel == "d3d12va")
            .unwrap();
        assert!(cuda < d3d12);
    }

    #[test]
    #[ignore = "requires FFmpeg and a working hardware encoder and decoder"]
    fn hardware_round_trip() {
        let path = ffmpeg_path().expect("set AURORA_FFMPEG to FFmpeg");
        let (width, height) = (1280, 720);
        let sample = |red| Arc::new([red, 100, 200, 255].repeat((width * height) as usize));
        let started = std::time::Instant::now();
        let (mut encoder, first) = Encoder::open(&path, width, height, 72, sample(20)).unwrap();
        let encode_start = started.elapsed();
        let (mut decoder, decoded) = Decoder::open(&path, width, height, Arc::new(first)).unwrap();
        println!(
            "encoder={} encode_start={encode_start:?} round_trip_start={:?}",
            encoder.codec_name,
            started.elapsed()
        );
        assert!(decoded[0].abs_diff(20) <= 8, "{:?}", &decoded[..4]);
        for red in [80, 140, 30, 200] {
            let started = std::time::Instant::now();
            let coded = encoder.encode(sample(red)).unwrap();
            let size = coded.len();
            let decoded = decoder.decode(Arc::new(coded)).unwrap();
            println!("steady_state={:?} bytes={size}", started.elapsed());
            assert!(decoded[0].abs_diff(red) <= 8, "{:?}", &decoded[..4]);
        }
    }
}
