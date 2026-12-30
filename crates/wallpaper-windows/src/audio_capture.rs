//! Pure-Rust WASAPI loopback audio capture + 256-point Radix-2 FFT spectrum analyzer.
//!
//! Captures desktop audio in shared loopback mode (`AUDCLNT_STREAMFLAGS_LOOPBACK`) ONLY
//! when the Audio Visualizer widget is enabled, sleeping on a `Condvar` (0% CPU) otherwise.

use std::f32::consts::PI;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub const NUM_BARS: usize = 24;
const FFT_SIZE: usize = 256;
const BANDS_16: usize = 16;
const BANDS_WINDOW: usize = 1024;

struct CaptureControl {
    enabled: bool,
    stop: bool,
}

pub struct AudioVisualizerCapture {
    control: Arc<(Mutex<CaptureControl>, Condvar)>,
    bars: Arc<Mutex<Vec<f32>>>,
    bands_16: Arc<Mutex<[f32; BANDS_16]>>,
    thread: Option<JoinHandle<()>>,
}

impl Default for AudioVisualizerCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioVisualizerCapture {
    pub fn new() -> Self {
        let control = Arc::new((
            Mutex::new(CaptureControl {
                enabled: false,
                stop: false,
            }),
            Condvar::new(),
        ));
        let bars = Arc::new(Mutex::new(vec![0.0f32; NUM_BARS]));
        let bands_16 = Arc::new(Mutex::new([0.0f32; BANDS_16]));
        let ctrl_bg = Arc::clone(&control);
        let bars_bg = Arc::clone(&bars);
        let bands_16_bg = Arc::clone(&bands_16);

        let thread = thread::Builder::new()
            .name("rw-wasapi-fft".into())
            .spawn(move || run_capture_loop(ctrl_bg, bars_bg, bands_16_bg))
            .ok();

        Self {
            control,
            bars,
            bands_16,
            thread,
        }
    }

    pub fn start() -> Self {
        let capture = Self::new();
        capture.set_enabled(true);
        capture
    }

    pub fn stop(&self) {
        self.set_enabled(false);
    }

    pub fn latest_bands(&self) -> [f32; BANDS_16] {
        self.bands_16
            .lock()
            .map(|b| *b)
            .unwrap_or([0.0f32; BANDS_16])
    }

    pub fn set_enabled(&self, enabled: bool) {
        let (lock, cv) = &*self.control;
        if let Ok(mut g) = lock.lock() {
            if g.enabled != enabled {
                g.enabled = enabled;
                if !enabled {
                    if let Ok(mut b) = self.bars.lock() {
                        b.fill(0.0);
                    }
                    if let Ok(mut b16) = self.bands_16.lock() {
                        *b16 = [0.0f32; BANDS_16];
                    }
                }
                cv.notify_all();
            }
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.control.0.lock().map(|g| g.enabled).unwrap_or(false)
    }

    pub fn bars(&self) -> Vec<f32> {
        self.bars.lock().map(|b| b.clone()).unwrap_or_default()
    }
}

impl Drop for AudioVisualizerCapture {
    fn drop(&mut self) {
        let (lock, cv) = &*self.control;
        if let Ok(mut g) = lock.lock() {
            g.stop = true;
            cv.notify_all();
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

/// In-place iterative Cooley-Tukey Radix-2 FFT (`re.len() == im.len()`, power of two).
fn radix2_fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert_eq!(n, im.len());
    debug_assert!(n.is_power_of_two());

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Iterative butterfly stages
    let mut len = 2usize;
    while len <= n {
        let half = len / 2;
        let angle = -2.0 * PI / (len as f32);
        let (w_sin, w_cos) = angle.sin_cos();
        for start in (0..n).step_by(len) {
            let mut wr = 1.0f32;
            let mut wi = 0.0f32;
            for k in 0..half {
                let u_r = re[start + k];
                let u_i = im[start + k];
                let t_r = re[start + k + half] * wr - im[start + k + half] * wi;
                let t_i = re[start + k + half] * wi + im[start + k + half] * wr;
                re[start + k] = u_r + t_r;
                im[start + k] = u_i + t_i;
                re[start + k + half] = u_r - t_r;
                im[start + k + half] = u_i - t_i;
                let next_wr = wr * w_cos - wi * w_sin;
                wi = wr * w_sin + wi * w_cos;
                wr = next_wr;
            }
        }
        len <<= 1;
    }
}

/// Evaluates the single-frequency Goertzel DFT magnitude on already-windowed samples.
fn goertzel_magnitude(windowed: &[f32], freq_hz: f32, sample_rate: f32) -> f32 {
    let omega = 2.0 * PI * freq_hz / sample_rate;
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0f32;
    let mut s_prev2 = 0.0f32;
    for &x in windowed {
        let s = x + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    (s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2)
        .max(0.0)
        .sqrt()
}

/// Computes `NUM_BARS` normalized frequency magnitudes (`0.0..=1.0`) from `FFT_SIZE` mono samples.
pub fn compute_spectrum_bars(samples: &[f32]) -> Vec<f32> {
    let mut re = [0.0f32; FFT_SIZE];
    let mut im = [0.0f32; FFT_SIZE];
    let n = samples.len().min(FFT_SIZE);
    for i in 0..n {
        // Hann window
        let win = 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE as f32 - 1.0)).cos());
        re[i] = samples[i] * win;
    }

    radix2_fft(&mut re, &mut im);

    // Group lower-to-mid 96 bins logarithmically into 24 bars
    let max_bin = 96usize;
    let mut out = vec![0.0f32; NUM_BARS];
    for (bar, slot) in out.iter_mut().enumerate().take(NUM_BARS) {
        let t0 = (bar as f32) / (NUM_BARS as f32);
        let t1 = ((bar + 1) as f32) / (NUM_BARS as f32);
        let b0 = ((t0.powf(1.4) * (max_bin - 1) as f32).floor() as usize).clamp(1, max_bin - 1);
        let b1 = ((t1.powf(1.4) * (max_bin - 1) as f32).ceil() as usize).clamp(b0 + 1, max_bin);
        let mut peak = 0.0f32;
        for b in b0..b1 {
            let mag = (re[b] * re[b] + im[b] * im[b]).sqrt() / (FFT_SIZE as f32 * 0.25);
            if mag > peak {
                peak = mag;
            }
        }
        *slot = (peak * 1.8).sqrt().clamp(0.0, 1.0);
    }
    out
}

/// Computes 16 log-spaced frequency band energies (40 Hz..14 kHz), normalized `0.0..=1.0`,
/// using a Hann-windowed Radix-2 DFT with Goertzel refinement for narrow low-frequency bands.
pub fn compute_16_bands(samples: &[f32], sample_rate: u32) -> [f32; BANDS_16] {
    let mut out = [0.0f32; BANDS_16];
    if samples.is_empty() || sample_rate == 0 {
        return out;
    }

    let used_n = samples.len().min(4096);
    let slice = &samples[samples.len() - used_n..];
    let fft_len = (used_n.saturating_mul(2))
        .next_power_of_two()
        .clamp(512, 4096);
    let sr = sample_rate as f32;
    let nyquist = sr * 0.5;
    let denom = (used_n as f32 - 1.0).max(1.0);
    let norm_scale = (used_n as f32 * 0.25).max(1.0);

    let mut re = vec![0.0f32; fft_len];
    let mut im = vec![0.0f32; fft_len];
    for (idx, &x) in slice.iter().enumerate() {
        let win = if used_n > 1 {
            0.5 * (1.0 - (2.0 * PI * idx as f32 / denom).cos())
        } else {
            1.0
        };
        re[idx] = x * win;
    }
    let windowed = re[..used_n].to_vec();

    radix2_fft(&mut re, &mut im);

    let f_min = 40.0f32;
    let f_max = 14_000.0f32;
    let ratio = f_max / f_min;
    let half_fft = fft_len / 2;

    for (i, slot) in out.iter_mut().enumerate() {
        let f_lo = f_min * ratio.powf(i as f32 / BANDS_16 as f32);
        let f_hi = f_min * ratio.powf((i + 1) as f32 / BANDS_16 as f32);
        if f_lo >= nyquist {
            continue;
        }
        let eff_hi = f_hi.min(nyquist * 0.999);
        let k_start = ((f_lo * fft_len as f32) / sr).ceil().max(1.0) as usize;
        let k_end = ((eff_hi * fft_len as f32) / sr).floor() as usize;

        let mut peak_mag = 0.0f32;
        if k_start <= k_end && k_start < half_fft {
            let hi_bin = k_end.min(half_fft - 1);
            for k in k_start..=hi_bin {
                let mag = (re[k] * re[k] + im[k] * im[k]).sqrt();
                if mag > peak_mag {
                    peak_mag = mag;
                }
            }
        }
        // For narrow low-frequency bands (< 2 FFT bins), also probe exact geometric band center via Goertzel.
        if k_end < k_start || (k_end - k_start) < 2 {
            let f_mid = (f_lo * eff_hi).sqrt();
            if f_mid < nyquist {
                let g_mag = goertzel_magnitude(&windowed, f_mid, sr);
                if g_mag > peak_mag {
                    peak_mag = g_mag;
                }
            }
        }

        let norm = peak_mag / norm_scale;
        *slot = norm.powf(0.7).clamp(0.0, 1.0);
    }
    out
}

#[cfg(windows)]
unsafe fn query_default_render_endpoint_id() -> Option<String> {
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
    let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
    let id_pwstr = device.GetId().ok()?;
    let id = id_pwstr.to_string().ok();
    CoTaskMemFree(Some(id_pwstr.0 as *const _));
    id
}

/// Optional RAII guard registering the FFT capture thread with MMCSS ("Pro Audio") via `avrt.dll`.
#[cfg(windows)]
struct MmcssGuard {
    handle: isize,
    revert_fn: Option<unsafe extern "system" fn(isize) -> i32>,
}

#[cfg(windows)]
impl MmcssGuard {
    fn enter_pro_audio() -> Self {
        use windows::core::{s, w, PCSTR, PCWSTR};
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        type FnAvSet = unsafe extern "system" fn(PCWSTR, *mut u32) -> isize;
        type FnAvRevert = unsafe extern "system" fn(isize) -> i32;
        unsafe {
            let Ok(module) = LoadLibraryW(w!("avrt.dll")) else {
                return Self {
                    handle: 0,
                    revert_fn: None,
                };
            };
            let set_sym = GetProcAddress(module, s!("AvSetMmThreadCharacteristicsW") as PCSTR);
            let rev_sym = GetProcAddress(module, s!("AvRevertMmThreadCharacteristics") as PCSTR);
            let (Some(set_p), Some(rev_p)) = (set_sym, rev_sym) else {
                return Self {
                    handle: 0,
                    revert_fn: None,
                };
            };
            let set_fn: FnAvSet = std::mem::transmute(set_p);
            let rev_fn: FnAvRevert = std::mem::transmute(rev_p);
            let mut task_idx: u32 = 0;
            let handle = set_fn(w!("Pro Audio"), &mut task_idx);
            Self {
                handle,
                revert_fn: Some(rev_fn),
            }
        }
    }
}

#[cfg(windows)]
impl Drop for MmcssGuard {
    fn drop(&mut self) {
        if self.handle != 0 {
            if let Some(revert) = self.revert_fn {
                unsafe {
                    let _ = revert(self.handle);
                }
            }
            self.handle = 0;
        }
    }
}

#[cfg(windows)]
fn run_capture_loop(
    control: Arc<(Mutex<CaptureControl>, Condvar)>,
    bars: Arc<Mutex<Vec<f32>>>,
    bands_16: Arc<Mutex<[f32; BANDS_16]>>,
) {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let _mmcss = MmcssGuard::enter_pro_audio();

    let mut ring = vec![0.0f32; FFT_SIZE];
    let mut ring_pos = 0usize;
    let mut ring_16 = vec![0.0f32; BANDS_WINDOW];
    let mut ring_16_pos = 0usize;
    let mut smoothed = vec![0.0f32; NUM_BARS];
    let mut smoothed_16 = [0.0f32; BANDS_16];

    loop {
        {
            let (lock, cv) = &*control;
            let mut g = lock.lock().unwrap();
            while !g.enabled && !g.stop {
                g = cv.wait(g).unwrap();
            }
            if g.stop {
                break;
            }
        }

        let session_res: Result<(), ()> = unsafe {
            run_wasapi_session(
                &control,
                &bars,
                &bands_16,
                &mut ring,
                &mut ring_pos,
                &mut ring_16,
                &mut ring_16_pos,
                &mut smoothed,
                &mut smoothed_16,
            )
        };

        if session_res.is_err() {
            thread::sleep(Duration::from_millis(250));
        }
    }

    unsafe {
        CoUninitialize();
    }
}

#[cfg(windows)]
unsafe fn activate_process_excluding_loopback_client(
) -> Result<(windows::Win32::Media::Audio::IAudioClient, usize, u16, u32), ()> {
    use windows::core::{implement, Interface, HRESULT, PROPVARIANT};
    use windows::Win32::Media::Audio::{
        ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
        IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
        IAudioClient, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
        AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
        PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{IAgileObject, IAgileObject_Impl};

    #[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
    struct LoopbackCompletionHandler {
        done: Arc<(Mutex<bool>, Condvar)>,
    }

    impl IAgileObject_Impl for LoopbackCompletionHandler_Impl {}

    impl IActivateAudioInterfaceCompletionHandler_Impl for LoopbackCompletionHandler_Impl {
        fn ActivateCompleted(
            &self,
            _activateoperation: Option<&IActivateAudioInterfaceAsyncOperation>,
        ) -> windows::core::Result<()> {
            let (lock, cv) = &*self.done;
            if let Ok(mut ready) = lock.lock() {
                *ready = true;
                cv.notify_all();
            }
            Ok(())
        }
    }

    #[repr(C)]
    struct BlobPropVariant {
        vt: u16,
        reserved1: u16,
        reserved2: u16,
        reserved3: u16,
        cb_size: u32,
        #[cfg(target_pointer_width = "64")]
        _pad: u32,
        p_blob_data: *mut u8,
    }

    const VT_BLOB: u16 = 65;

    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: std::process::id(),
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };

    let propvar = BlobPropVariant {
        vt: VT_BLOB,
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        cb_size: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
        #[cfg(target_pointer_width = "64")]
        _pad: 0,
        p_blob_data: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS).cast::<u8>(),
    };

    let done = Arc::new((Mutex::new(false), Condvar::new()));
    let handler: IActivateAudioInterfaceCompletionHandler = LoopbackCompletionHandler {
        done: Arc::clone(&done),
    }
    .into();

    let op = ActivateAudioInterfaceAsync(
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        &IAudioClient::IID,
        Some((&propvar as *const BlobPropVariant).cast::<PROPVARIANT>()),
        &handler,
    )
    .map_err(|_| ())?;

    {
        let (lock, cv) = &*done;
        let mut ready = lock.lock().map_err(|_| ())?;
        if !*ready {
            let (guard, _) = cv
                .wait_timeout_while(ready, Duration::from_secs(2), |r| !*r)
                .map_err(|_| ())?;
            ready = guard;
        }
        if !*ready {
            return Err(());
        }
    }

    let mut activate_hr = HRESULT(0);
    let mut activated_unk = None;
    op.GetActivateResult(&mut activate_hr, &mut activated_unk)
        .map_err(|_| ())?;
    if activate_hr.is_err() {
        return Err(());
    }
    let client: IAudioClient = activated_unk.ok_or(())?.cast().map_err(|_| ())?;

    // Process loopback virtual device requires an explicit capture format (GetMixFormat returns E_NOTIMPL).
    const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 3;
    let wfx = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT_TAG,
        nChannels: 2,
        nSamplesPerSec: 48_000,
        nAvgBytesPerSec: 48_000 * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    client
        .Initialize(
            windows::Win32::Media::Audio::AUDCLNT_SHAREMODE_SHARED,
            windows::Win32::Media::Audio::AUDCLNT_STREAMFLAGS_LOOPBACK,
            200_000,
            0,
            &wfx,
            None,
        )
        .map_err(|_| ())?;

    Ok((
        client,
        wfx.nBlockAlign as usize,
        wfx.wBitsPerSample,
        wfx.nSamplesPerSec,
    ))
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
unsafe fn run_wasapi_session(
    control: &Arc<(Mutex<CaptureControl>, Condvar)>,
    bars: &Arc<Mutex<Vec<f32>>>,
    bands_16: &Arc<Mutex<[f32; BANDS_16]>>,
    ring: &mut [f32],
    ring_pos: &mut usize,
    ring_16: &mut [f32],
    ring_16_pos: &mut usize,
    smoothed: &mut [f32],
    smoothed_16: &mut [f32; BANDS_16],
) -> Result<(), ()> {
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

    let (audio_client, block_align, bits, sample_rate, using_process_loopback) =
        if let Ok((c, align, b, rate)) = activate_process_excluding_loopback_client() {
            (c, align, b, rate, true)
        } else {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|_| ())?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|_| ())?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|_| ())?;
            let mix_fmt_ptr: *mut WAVEFORMATEX = client.GetMixFormat().map_err(|_| ())?;
            let align = (*mix_fmt_ptr).nBlockAlign.max(4) as usize;
            let sample_bits = (*mix_fmt_ptr).wBitsPerSample;
            let rate = (*mix_fmt_ptr).nSamplesPerSec.max(8000);

            let init_res = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                200_000,
                0,
                mix_fmt_ptr,
                None,
            );
            CoTaskMemFree(Some(mix_fmt_ptr as *const _));
            init_res.map_err(|_| ())?;
            (client, align, sample_bits, rate, false)
        };

    const AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY: u32 = 0x1;
    const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;

    let initial_endpoint_id = if !using_process_loopback {
        query_default_render_endpoint_id()
    } else {
        None
    };
    let mut last_endpoint_check = std::time::Instant::now();

    let capture: IAudioCaptureClient = audio_client.GetService().map_err(|_| ())?;
    audio_client.Start().map_err(|_| ())?;

    loop {
        {
            let g = control.0.lock().unwrap();
            if g.stop || !g.enabled {
                break;
            }
        }

        // Reconnect automatically if the user changes the default playback device (e.g. headset).
        if !using_process_loopback
            && last_endpoint_check.elapsed() >= Duration::from_secs(2)
        {
            last_endpoint_check = std::time::Instant::now();
            if query_default_render_endpoint_id() != initial_endpoint_id {
                break;
            }
        }

        let mut packet_len = capture.GetNextPacketSize().unwrap_or(0);
        let mut got_audio = false;
        while packet_len > 0 {
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut num_frames = 0u32;
            let mut flags = 0u32;
            if capture
                .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                .is_ok()
            {
                if (flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY) != 0 {
                    // Drain stale history on discontinuity so the FFT recovers cleanly.
                    ring.fill(0.0);
                    *ring_pos = 0;
                    ring_16.fill(0.0);
                    *ring_16_pos = 0;
                }
                if !data_ptr.is_null()
                    && num_frames > 0
                    && (flags & AUDCLNT_BUFFERFLAGS_SILENT) == 0
                {
                    got_audio = true;
                    let bytes =
                        std::slice::from_raw_parts(data_ptr, (num_frames as usize) * block_align);
                    for frame in bytes.chunks_exact(block_align) {
                        let sample = if bits == 32 && frame.len() >= 4 {
                            f32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]])
                        } else if bits == 16 && frame.len() >= 2 {
                            i16::from_le_bytes([frame[0], frame[1]]) as f32 / 32768.0
                        } else {
                            0.0
                        };
                        ring[*ring_pos] = sample;
                        *ring_pos = (*ring_pos + 1) % FFT_SIZE;
                        ring_16[*ring_16_pos] = sample;
                        *ring_16_pos = (*ring_16_pos + 1) % BANDS_WINDOW;
                    }
                }
                let _ = capture.ReleaseBuffer(num_frames);
            }
            packet_len = capture.GetNextPacketSize().unwrap_or(0);
        }

        if got_audio {
            let mut ordered = [0.0f32; FFT_SIZE];
            for i in 0..FFT_SIZE {
                ordered[i] = ring[(*ring_pos + i) % FFT_SIZE];
            }
            let next = compute_spectrum_bars(&ordered);
            for i in 0..NUM_BARS {
                smoothed[i] = smoothed[i] * 0.55 + next[i] * 0.45;
            }

            let mut ordered_16 = [0.0f32; BANDS_WINDOW];
            for i in 0..BANDS_WINDOW {
                ordered_16[i] = ring_16[(*ring_16_pos + i) % BANDS_WINDOW];
            }
            let next_16 = compute_16_bands(&ordered_16, sample_rate);
            for i in 0..BANDS_16 {
                smoothed_16[i] = smoothed_16[i] * 0.55 + next_16[i] * 0.45;
            }
        } else {
            for v in smoothed.iter_mut() {
                *v *= 0.84;
            }
            for v in smoothed_16.iter_mut() {
                *v *= 0.84;
            }
        }

        if let Ok(mut b) = bars.lock() {
            *b = smoothed.to_owned();
        }
        if let Ok(mut b16) = bands_16.lock() {
            *b16 = *smoothed_16;
        }

        thread::sleep(Duration::from_millis(24));
    }

    let _ = audio_client.Stop();
    Ok(())
}

#[cfg(not(windows))]
fn run_capture_loop(
    _control: Arc<(Mutex<CaptureControl>, Condvar)>,
    _bars: Arc<Mutex<Vec<f32>>>,
    _bands_16: Arc<Mutex<[f32; BANDS_16]>>,
) {
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_detects_sine_peak_and_silence() {
        let silence = [0.0f32; FFT_SIZE];
        let silent_bars = compute_spectrum_bars(&silence);
        assert_eq!(silent_bars.len(), NUM_BARS);
        assert!(silent_bars.iter().all(|&v| v == 0.0));

        let mut sine = [0.0f32; FFT_SIZE];
        for (i, s) in sine.iter_mut().enumerate() {
            *s = (2.0 * PI * 1000.0 * (i as f32 / 48000.0)).sin();
        }
        let bars = compute_spectrum_bars(&sine);
        assert_eq!(bars.len(), NUM_BARS);
        assert!(bars.iter().any(|&v| v > 0.25));
    }

    #[test]
    fn compute_16_bands_silence_and_frequency_separation() {
        let silence = [0.0f32; BANDS_WINDOW];
        let silent_bands = compute_16_bands(&silence, 48_000);
        assert!(silent_bands.iter().all(|&v| v == 0.0));

        let empty_bands = compute_16_bands(&[], 48_000);
        assert!(empty_bands.iter().all(|&v| v == 0.0));

        let mut low_sine = [0.0f32; BANDS_WINDOW];
        for (i, s) in low_sine.iter_mut().enumerate() {
            *s = (2.0 * PI * 80.0 * (i as f32 / 48_000.0)).sin();
        }
        let low_bands = compute_16_bands(&low_sine, 48_000);
        let low_energy: f32 = low_bands[..4].iter().sum();
        let low_high_leak: f32 = low_bands[10..].iter().sum();
        assert!(
            low_energy > 0.8 && low_energy > low_high_leak * 4.0,
            "expected low-frequency peak in bands 0..4, got {low_bands:?}"
        );

        let mut high_sine = [0.0f32; BANDS_WINDOW];
        for (i, s) in high_sine.iter_mut().enumerate() {
            *s = (2.0 * PI * 6_000.0 * (i as f32 / 48_000.0)).sin();
        }
        let high_bands = compute_16_bands(&high_sine, 48_000);
        let high_energy: f32 = high_bands[10..].iter().sum();
        let high_low_leak: f32 = high_bands[..4].iter().sum();
        assert!(
            high_energy > 0.8 && high_energy > high_low_leak * 4.0,
            "expected high-frequency peak in bands 10..16, got {high_bands:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn process_loopback_activation_params_layout() {
        use windows::Win32::Media::Audio::{
            AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
            AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
            PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
        };
        let params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: 1234,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        assert_eq!(
            params.ActivationType,
            AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK
        );
        unsafe {
            assert_eq!(params.Anonymous.ProcessLoopbackParams.TargetProcessId, 1234);
            assert_eq!(
                params.Anonymous.ProcessLoopbackParams.ProcessLoopbackMode,
                PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
            );
        }
        assert!(std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() >= 12);
    }
}
