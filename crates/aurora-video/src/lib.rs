//! Optional desktop H.264 using hardware codecs exposed by FFmpeg.

use std::{
    env,
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};

use anyhow::{anyhow, bail, Context, Result};
use aurora_proto::MAX_FRAME_BYTES;

const MAX_PIXELS: usize = 3840 * 4320;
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

/// Hardware encoder backends in preference order for the current platform.
///
/// Every entry is attempted until one can actually encode the first frame,
/// so an unavailable codec only costs a failed FFmpeg launch and never
/// changes the negotiated codec. Ordering puts the most common, lowest
/// latency vendor path first and the ARM/embedded fallbacks last.
fn encoder_backends() -> &'static [(&'static str, &'static [&'static str])] {
    if cfg!(windows) {
        &[QSV, NVENC, AMF, MEDIA_FOUNDATION]
    } else if cfg!(target_os = "macos") {
        &[VIDEO_TOOLBOX]
    } else {
        &[VAAPI, NVENC, QSV, AMF, V4L2M2M, RKMPP, OMX]
    }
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
        let backends = encoder_backends();
        let mut last_error = None;
        for &(codec_name, options) in backends {
            match Self::start(path, width, height, quality, codec_name, options)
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
        codec_name: &'static str,
        options: &[&str],
    ) -> Result<Self> {
        let mut command = ffmpeg(path);
        if codec_name == "h264_vaapi" {
            command
                .arg("-vaapi_device")
                .arg(vaapi_device().context("VAAPI render node unavailable")?);
        }
        let size = format!("{width}x{height}");
        let bitrate = (u64::from(width) * u64::from(height) * u64::from(quality.clamp(20, 92))
            / 24)
            .clamp(400_000, 20_000_000)
            .to_string();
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
                "30",
                "-i",
                "pipe:0",
                "-an",
                "-vf",
                vf,
                "-c:v",
                codec_name,
                "-threads",
                "1",
                "-g",
                "1",
                "-bf",
                "0",
                "-flags",
                "+low_delay",
                "-b:v",
                &bitrate,
            ])
            .args(options)
            .args([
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

fn vaapi_device() -> Option<PathBuf> {
    std::fs::read_dir("/dev/dri")
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        .map(|entry| entry.path())
        .min()
}

type DecodeBackend = (&'static str, &'static str);

/// Hardware decode accelerators in preference order for the current platform.
///
/// Like [`encoder_backends`], each entry is validated by decoding the first
/// frame, so a missing accelerator or driver only costs a failed launch. The
/// `qsv`/`cuda` entries cover Intel and NVIDIA GPUs that D3D11VA/DXVA2 or
/// VAAPI do not reach, while `v4l2m2m` covers ARM single-board computers.
fn decoder_backends() -> &'static [DecodeBackend] {
    if cfg!(windows) {
        &[
            ("d3d11va", "d3d11"),
            ("dxva2", "dxva2_vld"),
            ("qsv", "qsv"),
            ("cuda", "cuda"),
            ("d3d12va", "d3d12"),
        ]
    } else if cfg!(target_os = "macos") {
        &[("videotoolbox", "videotoolbox_vld")]
    } else {
        &[
            ("vaapi", "vaapi"),
            ("cuda", "cuda"),
            ("qsv", "qsv"),
            ("v4l2m2m", "drm_prime"),
        ]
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
        let backends = decoder_backends();
        let mut last_error = None;
        for &(accelerator, format) in backends {
            match Self::start(path, width, height, raw_bytes, accelerator, format)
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
                .arg(vaapi_device().context("VAAPI render node unavailable")?);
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

    #[test]
    fn backend_lists_are_nonempty_and_prefer_hardware() {
        let encoders = encoder_backends();
        let decoders = decoder_backends();
        assert!(!encoders.is_empty(), "every platform must try an encoder");
        assert!(!decoders.is_empty(), "every platform must try a decoder");
        // A hardware codec name is always the first element of an encoder
        // entry and the accelerator of a decoder entry.
        assert!(encoders.iter().all(|(codec, _)| codec.starts_with("h264_")));
        assert!(decoders.iter().all(|(accel, _)| !accel.is_empty()));
    }

    #[test]
    fn linux_backends_cover_arm_and_embedded_encoders() {
        if cfg!(target_os = "linux") {
            let names: Vec<&str> = encoder_backends().iter().map(|(codec, _)| *codec).collect();
            assert!(names.contains(&"h264_vaapi"));
            assert!(names.contains(&"h264_nvenc"));
            assert!(names.contains(&"h264_v4l2m2m"));
            assert!(names.contains(&"h264_rkmpp"));
            assert!(names.contains(&"h264_omx"));
        }
    }

    #[test]
    fn decoder_backends_cover_intel_nvidia_and_arm() {
        let accels: Vec<&str> = decoder_backends().iter().map(|(accel, _)| *accel).collect();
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
