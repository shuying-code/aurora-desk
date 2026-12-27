//! 视频能力探测服务（对应 Java 工程中的 `service` 包）。

mod probe;

pub use probe::{
    decoder_backends, encoder_backends, ffmpeg, ffmpeg_path, gpus, supports_encoder_option,
    vaapi_device,
};
#[cfg(test)]
pub(crate) use probe::{
    linux_decoder_backends, linux_encoder_backends, parse_option_names, ranked_gpus,
    windows_decoder_backends, windows_encoder_backends,
};
