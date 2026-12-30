//! An AAudio stream, straight on the NDK: the `ndk` crate's
//! `AudioStream::read` takes any non-zero result, a frame count included,
//! for an error.

use ndk_sys as ffi;

/// An open stream, closed on drop.
pub struct Stream {
    pub raw: *mut ffi::AAudioStream,
    /// `Microphone`, `Speaker` or `Game sound`, for its errors.
    what: &'static str,
}

impl Stream {
    /// Opens the stream `configure` describes, not started.
    ///
    /// # Safety
    /// The builder `configure` gets is valid only during the call, and any
    /// callback data it sets must outlive the stream.
    pub unsafe fn open(
        what: &'static str,
        configure: impl FnOnce(*mut ffi::AAudioStreamBuilder),
    ) -> Result<Stream, String> {
        let mut builder = std::ptr::null_mut();
        check(&format!("{what} create"), ffi::AAudio_createStreamBuilder(&mut builder))?;
        configure(builder);
        let mut raw = std::ptr::null_mut();
        let opened = ffi::AAudioStreamBuilder_openStream(builder, &mut raw);
        ffi::AAudioStreamBuilder_delete(builder);
        check(&format!("{what} open"), opened)?;
        Ok(Stream { raw, what })
    }

    pub fn start(&self) -> Result<(), String> {
        // SAFETY: an open stream.
        self.check("start", unsafe { ffi::AAudioStream_requestStart(self.raw) })
    }

    pub fn pause(&self) -> Result<(), String> {
        // SAFETY: an open stream.
        self.check("pause", unsafe { ffi::AAudioStream_requestPause(self.raw) })
    }

    /// How much of the buffer to use, in frames: what AAudio gave, which may
    /// be less.
    pub fn set_buffer(&self, frames: i32) -> Result<i32, String> {
        // SAFETY: an open stream.
        let set = unsafe { ffi::AAudioStream_setBufferSizeInFrames(self.raw, frames) };
        self.check("buffer", set.min(0))?;
        Ok(set)
    }

    pub fn rate(&self) -> u32 {
        // SAFETY: an open stream.
        unsafe { ffi::AAudioStream_getSampleRate(self.raw) }.max(1) as u32
    }

    pub fn channels(&self) -> usize {
        // SAFETY: an open stream.
        unsafe { ffi::AAudioStream_getChannelCount(self.raw) }.max(1) as usize
    }

    /// Reading and writing are in 16-bit samples: any other stream's buffer
    /// would be overrun.
    fn is_16_bit(&self) -> bool {
        // SAFETY: an open stream.
        unsafe { ffi::AAudioStream_getFormat(self.raw) == ffi::AAUDIO_FORMAT_PCM_I16 as i32 }
    }

    /// Reads what is waiting into `buffer` without blocking: the frames read.
    pub fn read(&mut self, buffer: &mut [i16]) -> Result<usize, String> {
        assert!(self.is_16_bit());
        let frames = (buffer.len() / self.channels()) as i32;
        // SAFETY: `buffer` holds `frames` of the stream's channels.
        let read =
            unsafe { ffi::AAudioStream_read(self.raw, buffer.as_mut_ptr().cast(), frames, 0) };
        self.check("read", read.min(0))?;
        Ok(read as usize)
    }

    /// Writes what the stream has room for from `samples` without
    /// blocking: the frames written.
    pub fn write(&mut self, samples: &[i16]) -> Result<usize, String> {
        assert!(self.is_16_bit());
        let frames = (samples.len() / self.channels()) as i32;
        // SAFETY: `samples` holds `frames` of the stream's channels.
        let wrote =
            unsafe { ffi::AAudioStream_write(self.raw, samples.as_ptr().cast(), frames, 0) };
        self.check("write", wrote.min(0))?;
        Ok(wrote as usize)
    }

    fn check(&self, step: &str, result: ffi::aaudio_result_t) -> Result<(), String> {
        check(&format!("{} {step}", self.what), result)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: opened by `Stream::open`, closed once.
        unsafe { ffi::AAudioStream_close(self.raw) };
    }
}

/// An AAudio result: `Ok` for `AAUDIO_OK`, else what failed and its name
/// (`Microphone read: AAUDIO_ERROR_DISCONNECTED`).
fn check(what: &str, result: ffi::aaudio_result_t) -> Result<(), String> {
    if result == ffi::AAUDIO_OK as ffi::aaudio_result_t {
        return Ok(());
    }
    // SAFETY: AAudio returns a static string for any result.
    let name = unsafe { std::ffi::CStr::from_ptr(ffi::AAudio_convertResultToText(result)) };
    Err(format!("{what}: {}", name.to_string_lossy()))
}
