//! The console's audio DSP (`chad.dll`): streams that convolve blocks of
//! float samples with an impulse response (reverb), or run other block
//! transforms, on a coprocessor.
//!
//! A title connects once with a memory block for the DSP, activates
//! streams, and submits one command per block (gains, an input and an
//! output buffer). Activation hands back a status block whose second word is
//! the ticket of the last completed command and whose fourth is its result;
//! the title checks it one block later and treats a late command as an
//! overrun. Supported convolutions run on dedicated workers by default.
//!
//! Mono convolutions of 1024-frame blocks are computed on the CPU ([`conv`]):
//! the only streams the title activates (one wet-only convolution on each
//! channel of its two reverb submixes; four 256-frame mixer blocks make one
//! command, gains 1 and 1). The impulse response is
//! the title's wave asset as stored, in the coprocessor's own layout:
//! 2048-float partitions of interleaved complex bins (a last partition
//! starting with the word 0xFFFFACE1 is a marker, not response), convolved
//! with a ring of the input blocks' spectra. The title's code computes no
//! transform, so the layout is read off the assets, not off the code.
// shortcut: stereo and 512-frame convolutions, and the other block
// transforms, are not computed (the title activates none); their outputs
// are zeros.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use super::apu::workers::{Pool, Workers};
use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;
const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;

const CONVOLUTION: u32 = 1;
/// Option bits that need a stereo stream, and one convolution refuses.
const STEREO_OPTIONS: u32 = 2 | 8;
const NOT_FOR_CONVOLUTION: u32 = 4;

pub struct Dsp {
    max_streams: u32,
    active: Mutex<u32>,
}

/// What activation describes.
#[repr(C, packed)]
pub struct StreamDesc {
    kind: u32,
    options: u32,
    frames: u32,
    channels: u32,
    ir_floats: u32,
    ir: *const f32,
}

/// The status block a stream's owner polls.
#[repr(C)]
pub struct Status {
    submitted: u32,
    completed: u32,
    reserved: u32,
    result: HRESULT,
}

pub struct Stream {
    dsp: *mut Dsp,
    frames: u32,
    channels: u32,
    status: Box<UnsafeCell<Status>>,
    id: u32,
    asynchronous: bool,
    blocks: Blocks,
    /// A mono convolution of 1024-frame blocks, computed here ([`conv`]);
    /// `None` for every other stream, whose output is silence.
    conv: Mutex<Option<conv::Convolver>>,
}

const MAX_IN_FLIGHT: u32 = 2;
static LATE: AtomicU64 = AtomicU64::new(0);
static FULL: AtomicU64 = AtomicU64::new(0);

/// The mixer must let the worker run when both slots are occupied. Share
/// the buffer pool's lock so checking capacity and parking cannot miss a
/// completion. The worker never holds this lock while convolving.
#[derive(Default)]
struct Blocks {
    state: Mutex<BlockState>,
    completed: Condvar,
}

#[derive(Default)]
struct BlockState {
    in_flight: u32,
    waiters: u32,
    spare: Option<Vec<f32>>,
}

impl Blocks {
    fn reserve(&self, copy: bool, ticket: u32) -> Option<Vec<f32>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let full = state.in_flight >= MAX_IN_FLIGHT;
        if full {
            state.waiters += 1;
            state = self
                .completed
                .wait_while(state, |s| s.in_flight >= MAX_IN_FLIGHT)
                .unwrap_or_else(|e| e.into_inner());
            state.waiters -= 1;
        }
        let late = state.in_flight != 0;
        state.in_flight += 1;
        let input = copy.then(|| state.spare.take().unwrap_or_default());
        drop(state);
        if full && FULL.fetch_add(1, Ordering::Relaxed) == 0 {
            tracing::warn!(
                "audio DSP: a block waited for room, {MAX_IN_FLIGHT} of its stream's blocks still in flight (said once)"
            );
        }
        if late && LATE.fetch_add(1, Ordering::Relaxed) < 5 {
            tracing::debug!(
                ticket,
                "audio DSP: block reserved while previous block still running"
            );
        }
        input
    }

    /// Last access to the stream. Notify under the lock so teardown cannot
    /// free the condition variable before this worker has finished using it.
    fn complete(&self, input: Option<Vec<f32>>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.spare.is_none() {
            state.spare = input;
        }
        state.in_flight -= 1;
        if state.waiters != 0 {
            self.completed.notify_all();
        }
    }

    fn drain(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.in_flight == 0 {
            return;
        }
        state.waiters += 1;
        let (mut state, timeout) = self
            .completed
            .wait_timeout_while(state, Duration::from_secs(5), |s| s.in_flight != 0)
            .unwrap_or_else(|e| e.into_inner());
        if timeout.timed_out() {
            let left = state.in_flight;
            drop(state);
            tracing::error!(
                left,
                "audio DSP: deactivate still waiting after 5 s for worker threads to drain"
            );
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state = self
                .completed
                .wait_while(guard, |s| s.in_flight != 0)
                .unwrap_or_else(|e| e.into_inner());
        }
        state.waiters -= 1;
    }
}

fn asynchronous() -> bool {
    super::apu::asynchronous()
}

pub(crate) fn wait_until_none(count: &AtomicU32, what: &str) {
    let since = std::time::Instant::now();
    let mut said = false;
    while count.load(Ordering::Acquire) != 0 {
        if !said && since.elapsed() > std::time::Duration::from_secs(5) {
            said = true;
            tracing::error!(what, left = count.load(Ordering::Relaxed), "audio: still waiting after 5 s for worker threads to drain");
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

struct Job {
    stream: *const Stream,
    input: Option<Vec<f32>>,
    title_input: *const f32,
    gains: [f32; 2],
    output: *mut f32,
    ticket: u32,
}

// SAFETY: stream outlives its blocks (deactivation drains `in_flight`), and
// `output` is the title's buffer for this block.
unsafe impl Send for Job {}

fn workers() -> &'static Workers<Job> {
    static WORKERS: OnceLock<Workers<Job>> = OnceLock::new();
    WORKERS.get_or_init(|| Workers::new(Pool::Dsp, run))
}

/// CPU convolution of mono 1024-frame blocks with a partitioned
/// frequency-domain impulse response.
pub mod conv {
    use std::sync::OnceLock;

    /// Frames in one block.
    pub const BLOCK: usize = 1024;
    /// The transform's size, and the floats in one impulse response
    /// partition (bins 0..1024, interleaved re/im).
    const N: usize = 2 * BLOCK;
    /// The first word of a trailing partition that is not response.
    const MARKER: u32 = 0xFFFF_ACE1;

    const FFT_LOG2: u32 = N.trailing_zeros();
    const IFFT_SCALE: f32 = 2.0 / N as f32;

    struct FftPlan {
        bit_rev: [u16; N],
        fwd_re: Vec<f32>,
        fwd_im: Vec<f32>,
        inv_re: Vec<f32>,
        inv_im: Vec<f32>,
    }

    static FFT_PLAN: OnceLock<FftPlan> = OnceLock::new();

    fn fft_plan() -> &'static FftPlan {
        FFT_PLAN.get_or_init(|| {
            let mut bit_rev = [0; N];
            let shift = u16::BITS - FFT_LOG2;
            for i in 0..N {
                bit_rev[i] = (i as u16).reverse_bits() >> shift;
            }
            let mut fwd_re = Vec::with_capacity(N - 1);
            let mut fwd_im = Vec::with_capacity(N - 1);
            let mut inv_re = Vec::with_capacity(N - 1);
            let mut inv_im = Vec::with_capacity(N - 1);
            for stage in 0..FFT_LOG2 {
                let half = 1usize << stage;
                let len = (half << 1) as f64;
                for k in 0..half {
                    let angle = 2.0 * std::f64::consts::PI * (k as f64) / len;
                    let (sin, cos) = angle.sin_cos();
                    let (c, s) = (cos as f32, sin as f32);
                    fwd_re.push(c);
                    fwd_im.push(-s);
                    inv_re.push(c);
                    inv_im.push(s);
                }
            }
            FftPlan {
                bit_rev,
                fwd_re,
                fwd_im,
                inv_re,
                inv_im,
            }
        })
    }

    #[inline(always)]
    fn fft_butterfly_block(
        are: &mut [f32],
        aim: &mut [f32],
        bre: &mut [f32],
        bim: &mut [f32],
        wr: &[f32],
        wi: &[f32],
    ) {
        let len = are
            .len()
            .min(aim.len())
            .min(bre.len())
            .min(bim.len())
            .min(wr.len())
            .min(wi.len());
        let are = &mut are[..len];
        let aim = &mut aim[..len];
        let bre = &mut bre[..len];
        let bim = &mut bim[..len];
        let wr = &wr[..len];
        let wi = &wi[..len];
        for k in 0..len {
            let (ar, ai) = (are[k], aim[k]);
            let (br, bi) = (bre[k], bim[k]);
            let (cr, ci) = (wr[k], wi[k]);
            let tr = br * cr - bi * ci;
            let ti = br * ci + bi * cr;
            are[k] = ar + tr;
            aim[k] = ai + ti;
            bre[k] = ar - tr;
            bim[k] = ai - ti;
        }
    }

    /// In-place radix-2 DIT FFT over split real/imaginary arrays (unnormalized for
    /// both forward and inverse) so butterfly stages auto-vectorize cleanly.
    fn fft(re: &mut [f32; N], im: &mut [f32; N], inverse: bool) {
        let plan = fft_plan();
        for i in 0..N {
            let j = plan.bit_rev[i] as usize;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let (tw_re, tw_im) = if inverse {
            (plan.inv_re.as_slice(), plan.inv_im.as_slice())
        } else {
            (plan.fwd_re.as_slice(), plan.fwd_im.as_slice())
        };
        // Stage 0 (half = 1): twiddle is (1.0, 0.0).
        for (rc, ic) in re.chunks_exact_mut(2).zip(im.chunks_exact_mut(2)) {
            let (ar, br) = (rc[0], rc[1]);
            let (ai, bi) = (ic[0], ic[1]);
            rc[0] = ar + br;
            rc[1] = ar - br;
            ic[0] = ai + bi;
            ic[1] = ai - bi;
        }
        // Stage 1 (half = 2): two butterflies per 4-element block.
        let (c0r, c0i, c1r, c1i) = (tw_re[1], tw_im[1], tw_re[2], tw_im[2]);
        for (rc, ic) in re.chunks_exact_mut(4).zip(im.chunks_exact_mut(4)) {
            let (t0r, t0i) = (rc[2] * c0r - ic[2] * c0i, rc[2] * c0i + ic[2] * c0r);
            let (t1r, t1i) = (rc[3] * c1r - ic[3] * c1i, rc[3] * c1i + ic[3] * c1r);
            let (a0r, a0i, a1r, a1i) = (rc[0], ic[0], rc[1], ic[1]);
            rc[0] = a0r + t0r;
            ic[0] = a0i + t0i;
            rc[2] = a0r - t0r;
            ic[2] = a0i - t0i;
            rc[1] = a1r + t1r;
            ic[1] = a1i + t1i;
            rc[3] = a1r - t1r;
            ic[3] = a1i - t1i;
        }
        for stage in 2..FFT_LOG2 {
            let half = 1usize << stage;
            let step = half << 1;
            let wr = &tw_re[(half - 1)..(half - 1 + half)];
            let wi = &tw_im[(half - 1)..(half - 1 + half)];
            for (rc, ic) in re.chunks_exact_mut(step).zip(im.chunks_exact_mut(step)) {
                let (are, bre) = rc.split_at_mut(half);
                let (aim, bim) = ic.split_at_mut(half);
                fft_butterfly_block(are, aim, bre, bim, wr, wi);
            }
        }
    }

    /// V2.8 (CPU, opt-in, off by default): `BOGDY_DSP_FMA=1` runs the
    /// spectrum multiply-accumulate of each partition with fused
    /// multiply-adds (AVX2+FMA, checked at run time): two operations per
    /// lane instead of four, on the audio workers. Results differ from the
    /// plain path only in the last bit of rounding.
    fn fma_on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            let asked = matches!(
                std::env::var("BOGDY_DSP_FMA").ok().as_deref().map(str::trim),
                Some("1" | "on" | "true" | "yes")
            );
            let on = asked && std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma");
            if asked {
                tracing::info!(on, "audio DSP: fused multiply-add convolution (BOGDY_DSP_FMA)");
            }
            on
        })
    }

    /// `acc += x * h` over one partition's bins, complex, with FMA.
    ///
    /// # Safety
    /// The processor must support AVX2 and FMA.
    #[target_feature(enable = "avx2,fma")]
    unsafe fn mac_fma(acc_re: &mut [f32], acc_im: &mut [f32], xr: &[f32], xi: &[f32], hr: &[f32], hi: &[f32]) {
        let n = acc_re.len().min(acc_im.len()).min(xr.len()).min(xi.len()).min(hr.len()).min(hi.len());
        let (acc_re, acc_im) = (&mut acc_re[..n], &mut acc_im[..n]);
        let (xr, xi, hr, hi) = (&xr[..n], &xi[..n], &hr[..n], &hi[..n]);
        for b in 0..n {
            acc_re[b] = xr[b].mul_add(hr[b], (-xi[b]).mul_add(hi[b], acc_re[b]));
            acc_im[b] = xr[b].mul_add(hi[b], xi[b].mul_add(hr[b], acc_im[b]));
        }
    }

    pub struct Convolver {
        ir_re: Vec<f32>,
        ir_im: Vec<f32>,
        num_partitions: usize,
        level: f32,
        ring_re: Vec<f32>,
        ring_im: Vec<f32>,
        ring_head: usize,
        fft_re: Box<[f32; N]>,
        fft_im: Box<[f32; N]>,
    }

    impl Convolver {
        /// From the title's impulse response, excluding its trailing marker.
        pub fn new(ir_slice: &[f32]) -> Option<Self> {
            let mut num_partitions = ir_slice.len() / N;
            if num_partitions > 0 && ir_slice[(num_partitions - 1) * N].to_bits() == MARKER {
                num_partitions -= 1;
            }
            if num_partitions == 0 {
                return None;
            }
            let mut ir_re = Vec::with_capacity(num_partitions * BLOCK);
            let mut ir_im = Vec::with_capacity(num_partitions * BLOCK);
            for p in 0..num_partitions {
                let part = &ir_slice[p * N..(p + 1) * N];
                for b in 0..BLOCK {
                    ir_re.push(part[2 * b]);
                    ir_im.push(part[2 * b + 1]);
                }
            }
            // A unit impulse is stored as 0.5 in every bin ([`IFFT_SCALE`]), so
            // the response's energy is the bins' squares over BLOCK / 4.
            let energy: f64 = ir_re
                .iter()
                .chain(&ir_im)
                .map(|&v| f64::from(v) * f64::from(v))
                .sum::<f64>()
                / (BLOCK / 4) as f64;
            let level = energy.sqrt() as f32;
            Some(Self {
                level: if level.is_finite() { level } else { 1.0 },
                ir_re,
                ir_im,
                num_partitions,
                ring_re: vec![0.0; num_partitions * BLOCK],
                ring_im: vec![0.0; num_partitions * BLOCK],
                ring_head: 0,
                fft_re: Box::new([0.0; N]),
                fft_im: Box::new([0.0; N]),
            })
        }

        /// The convolution's output level against its input's (RMS, for a
        /// wide-band input): what a send comes back at.
        pub fn level(&self) -> f32 {
            self.level
        }

        /// The response's partitions of [`BLOCK`] frames each.
        pub fn partitions(&self) -> usize {
            self.num_partitions
        }

        pub fn process(&mut self, input: &[f32; BLOCK], gains: [f32; 2], output: &mut [f32]) {
            // A single NaN or infinity would contaminate every bin and stay
            // in the ring for the entire response (upstream #5132).
            for (dst, &sample) in self.fft_re[..BLOCK].iter_mut().zip(input) {
                *dst = if sample.is_finite() { sample } else { 0.0 };
            }
            self.fft_re[BLOCK..].fill(0.0);
            self.fft_im.fill(0.0);

            fft(&mut self.fft_re, &mut self.fft_im, false);

            let head = self.ring_head;
            let head_offset = head * BLOCK;
            self.ring_re[head_offset..head_offset + BLOCK].copy_from_slice(&self.fft_re[..BLOCK]);
            self.ring_im[head_offset..head_offset + BLOCK].copy_from_slice(&self.fft_im[..BLOCK]);

            let split = head_offset + BLOCK;
            let (ring_re_first, ring_re_second) = self.ring_re.split_at(split);
            let (ring_im_first, ring_im_second) = self.ring_im.split_at(split);
            let (ir_re_first, ir_re_second) = self.ir_re.split_at(split);
            let (ir_im_first, ir_im_second) = self.ir_im.split_at(split);

            let acc_re = &mut self.fft_re[..BLOCK];
            let acc_im = &mut self.fft_im[..BLOCK];
            acc_re.fill(0.0);
            acc_im.fill(0.0);
            for (rr, ri, ir, ii) in [
                (ring_re_first, ring_im_first, ir_re_first, ir_im_first),
                (ring_re_second, ring_im_second, ir_re_second, ir_im_second),
            ] {
                for (((xr, xi), ir_p), ii_p) in rr
                    .chunks_exact(BLOCK)
                    .rev()
                    .zip(ri.chunks_exact(BLOCK).rev())
                    .zip(ir.chunks_exact(BLOCK))
                    .zip(ii.chunks_exact(BLOCK))
                {
                    if fma_on() {
                        // SAFETY: `fma_on` checked AVX2 and FMA on this processor.
                        unsafe { mac_fma(acc_re, acc_im, xr, xi, ir_p, ii_p) };
                        continue;
                    }
                    for b in 0..BLOCK {
                        let (xr, xi, ir_v, ii_v) = (xr[b], xi[b], ir_p[b], ii_p[b]);
                        acc_re[b] += xr * ir_v - xi * ii_v;
                        acc_im[b] += xr * ii_v + xi * ir_v;
                    }
                }
            }

            self.ring_head = if head + 1 == self.num_partitions {
                0
            } else {
                head + 1
            };

            self.fft_re[BLOCK] = 0.0;
            self.fft_im[BLOCK] = 0.0;
            for b in 1..BLOCK {
                self.fft_re[N - b] = self.fft_re[b];
                self.fft_im[N - b] = -self.fft_im[b];
            }

            fft(&mut self.fft_re, &mut self.fft_im, true);

            let gain_start = gains[0];
            let gain_step = (gains[1] - gains[0]) / (BLOCK as f32);
            for (i, (dst, &re)) in output[..BLOCK]
                .iter_mut()
                .zip(&self.fft_re[BLOCK..N])
                .enumerate()
            {
                let gain = gain_start + gain_step * (i as f32);
                *dst = re * IFFT_SCALE * gain;
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn fma_multiply_accumulate_matches_the_plain_one() {
        if !(std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")) {
            return;
        }
        let n = 64;
        let f = |k: usize, s: f32| ((k as f32) * s).sin();
        let (xr, xi, hr, hi): (Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>) =
            ((0..n).map(|k| f(k, 0.3)).collect(), (0..n).map(|k| f(k, 0.7)).collect(), (0..n).map(|k| f(k, 1.1)).collect(), (0..n).map(|k| f(k, 1.9)).collect());
        let (mut ar, mut ai) = (vec![0.25f32; n], vec![-0.5f32; n]);
        // SAFETY: checked above.
        unsafe { mac_fma(&mut ar, &mut ai, &xr, &xi, &hr, &hi) };
        for b in 0..n {
            let er = 0.25 + xr[b] * hr[b] - xi[b] * hi[b];
            let ei = -0.5 + xr[b] * hi[b] + xi[b] * hr[b];
            assert!((ar[b] - er).abs() < 1e-5 && (ai[b] - ei).abs() < 1e-5, "bin {b}");
        }
    }

    #[test]
    fn convolution_keeps_partition_order_as_ring_wraps() {
        let weights = [0.5, 0.25, -0.125];
        let mut ir = vec![0.0; N * (weights.len() + 1)];
        for (i, &weight) in weights.iter().enumerate() {
            ir[i * N] = weight;
        }
        ir[weights.len() * N] = f32::from_bits(MARKER);
        let mut convolver = Convolver::new(&ir).unwrap();
        let inputs = [1.0, 3.0, -2.0, 0.0, 5.0, -4.0, 0.5, 1.0];
        let mut output = [0.0; BLOCK];
        for (i, &value) in inputs.iter().enumerate() {
            convolver.process(&[value; BLOCK], [0.5, 1.0], &mut output);
            let expected: f32 = weights
                .iter()
                .zip(inputs[..=i].iter().rev())
                .map(|(w, x)| w * x)
                .sum();
            for (j, &sample) in output.iter().enumerate() {
                let gain = 0.5 + 0.5 * j as f32 / BLOCK as f32;
                assert!(
                    (sample - expected * gain).abs() < 1e-5,
                    "block {i}, sample {j}"
                );
            }
        }
    }
}

/// One block of work.
#[repr(C)]
pub struct Command {
    gains: [f32; 2],
    input: *const f32,
    output: *mut f32,
    reserved: u64,
}

pub extern "system" fn XDspConnectWithMaximumStreamLimit(
    base: *mut c_void,
    base_length: u32,
    ir_seconds: u32,
    max_streams: u32,
    max_channels: u32,
    out: *mut *mut Dsp,
) -> HRESULT {
    if base.is_null()
        || !(0x1_0000..=0x1F40_0000).contains(&base_length)
        || ir_seconds > 0x80
        || max_streams > 0x100
        || max_channels > 2
    {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return E_POINTER;
    }
    tracing::debug!(
        base_length,
        ir_seconds,
        max_streams,
        max_channels,
        "audio DSP: connected"
    );
    let dsp = Box::new(Dsp {
        max_streams,
        active: Mutex::new(0),
    });
    // SAFETY: checked non-null.
    unsafe { out.write(Box::into_raw(dsp)) };
    S_OK
}

pub extern "system" fn XDspDisconnect(dsp: *mut Dsp) -> HRESULT {
    if dsp.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspConnectWithMaximumStreamLimit`; disconnected once.
    let active = *unsafe { &*dsp }.active.lock().unwrap_or_else(|e| e.into_inner());
    if active != 0 {
        tracing::warn!(active, "audio DSP: disconnected with streams still active; keeping connection alive for them");
        return S_OK;
    }
    drop(unsafe { Box::from_raw(dsp) });
    S_OK
}

fn valid(desc: &StreamDesc) -> bool {
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    let shape = if kind == CONVOLUTION {
        (1..=2).contains(&channels)
            && matches!(frames, 0x200 | 0x400)
            && options & NOT_FOR_CONVOLUTION == 0
    } else {
        channels == 1 && matches!(frames, 0x200 | 0x400 | 0x800)
    };
    shape && (options & STEREO_OPTIONS == 0 || channels == 2)
}

pub extern "system" fn XDspActivate(
    dsp: *mut Dsp,
    desc: *const StreamDesc,
    status: *mut *const Status,
    stream: *mut *mut Stream,
) -> HRESULT {
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    if dsp.is_null() || desc.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes its description.
    let desc = unsafe { &*desc };
    if !valid(desc) {
        return E_INVALIDARG;
    }
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    tracing::trace!(
        kind,
        options,
        frames,
        channels,
        "audio DSP stream: activated"
    );
    {
        // SAFETY: a connection from `XDspConnectWithMaximumStreamLimit`.
        let dsp = unsafe { &*dsp };
        let mut active = dsp.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active >= dsp.max_streams {
            return E_OUTOFMEMORY;
        }
        *active += 1;
    }
    let conv = if kind == CONVOLUTION && channels == 1 && frames == conv::BLOCK as u32 {
        let (ir, ir_floats) = (desc.ir, desc.ir_floats);
        // SAFETY: the title's impulse response, `ir_floats` floats, read
        // (copied) here at activation as the hardware takes it.
        let ir = (!ir.is_null() && ir_floats != 0)
            .then(|| unsafe { std::slice::from_raw_parts(ir, ir_floats as usize) });
        ir.and_then(conv::Convolver::new)
    } else {
        None
    };
    if let Some(c) = &conv {
        // The title activates its few reverb streams once; the level tells a
        // report of one sound drowning another what the reverb sends weigh.
        tracing::info!(
            partitions = c.partitions(),
            level_db = format_args!("{:.1}", 20.0 * c.level().log10()),
            "audio DSP: reverb response loaded"
        );
    }
    static IDS: AtomicU32 = AtomicU32::new(0);
    let async_mode = conv.is_some() && asynchronous();
    let new = Box::new(Stream {
        dsp,
        frames: desc.frames,
        channels: desc.channels,
        status: Box::new(UnsafeCell::new(Status {
            submitted: 0,
            completed: 0,
            reserved: 0,
            result: S_OK,
        })),
        id: IDS.fetch_add(1, Ordering::Relaxed),
        asynchronous: async_mode,
        blocks: Blocks::default(),
        conv: Mutex::new(conv),
    });
    // SAFETY: checked non-null.
    unsafe {
        status.write(new.status.get().cast_const());
        stream.write(Box::into_raw(new));
    }
    S_OK
}

pub extern "system" fn XDspDeactivate(stream: *mut Stream) -> HRESULT {
    if stream.is_null() {
        return E_INVALIDARG;
    }
    // Wait for any in-flight worker block before freeing the stream.
    // SAFETY: made by `XDspActivate`, not yet deactivated.
    unsafe { &(*stream).blocks }.drain();
    // SAFETY: made by `XDspActivate`; deactivated once.
    let stream = unsafe { Box::from_raw(stream) };
    // SAFETY: the connection outlives its streams.
    let dsp = unsafe { &*stream.dsp };
    *dsp.active.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    S_OK
}

/// Submits one block: mono 1024-frame convolution runs asynchronously on
/// high-priority DSP workers (`BOGDY_AUDIO_ASYNC`, default on) off the title's
/// mixer thread; other modes write silence and complete at once.
pub extern "system" fn XDspSubmitCommand(
    stream: *mut Stream,
    command: *const Command,
    ticket: *mut u32,
) -> HRESULT {
    if stream.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a stream from `XDspActivate`, the title's command.
    let (s, command) = unsafe { (&*stream, &*command) };
    let status = s.status.get();
    // SAFETY: only the submitting thread writes `submitted`.
    let next = unsafe { std::ptr::read_volatile(&raw const (*status).submitted) }.wrapping_add(1);
    let input = if s.asynchronous {
        let copy = !command.output.is_null() && !command.input.is_null();
        s.blocks.reserve(copy, next).map(|mut block| {
            // SAFETY: mono 1024-frame convolution input block.
            let raw = unsafe { std::slice::from_raw_parts(command.input, conv::BLOCK) };
            block.clear();
            block.extend_from_slice(raw);
            block
        })
    } else {
        None
    };
    let job = Job {
        stream: s,
        input,
        title_input: command.input,
        gains: command.gains,
        output: command.output,
        ticket: next,
    };
    // SAFETY: the status block is read by title code on other threads.
    unsafe { std::ptr::write_volatile(&raw mut (*status).submitted, next) };
    if !ticket.is_null() {
        // SAFETY: optional out parameter.
        unsafe { ticket.write(next) };
    }
    if s.asynchronous {
        if let Err(job) = workers().send(s.id as usize, job) {
            run(job);
        }
    } else {
        run(job);
    }
    S_OK
}

fn run(job: Job) {
    let Job { stream, input, title_input, gains, output, ticket } = job;
    // SAFETY: stream outlives its blocks (deactivation drains `in_flight`).
    let s = unsafe { &*stream };
    let mut result = S_OK;
    if !output.is_null() {
        let mut conv = s.conv.lock().unwrap_or_else(|e| e.into_inner());
        let inline;
        let given: Option<&[f32; conv::BLOCK]> = match input.as_deref() {
            Some(copied) => copied.try_into().ok(),
            None if !title_input.is_null() && conv.is_some() => {
                // The title can convolve in place. Finish reading its input
                // before borrowing any of the same samples for output.
                // SAFETY: synchronous submission keeps the full input block live.
                inline = unsafe { title_input.cast::<[f32; conv::BLOCK]>().read_unaligned() };
                Some(&inline)
            }
            None => None,
        };
        match (conv.as_mut(), given) {
            (Some(c), Some(in_arr)) => {
                // SAFETY: output holds one block and input is a private copy.
                let out_slice = unsafe { std::slice::from_raw_parts_mut(output, conv::BLOCK) };
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if reverb_bypass() {
                        let k = reverb_bypass_gain(c.level());
                        dry_passthrough(in_arr, out_slice, [gains[0] * k, gains[1] * k]);
                    } else {
                        c.process(in_arr, gains, out_slice);
                    }
                }));
                if ran.is_err() {
                    tracing::error!("audio DSP: convolution panicked; outputting silence and disabling stream reverb");
                    out_slice.fill(0.0);
                    *conv = None;
                    result = E_FAIL;
                }
            }
            _ => {
                let samples = (s.frames * s.channels) as usize;
                // SAFETY: title's output buffer holds one block of the stream.
                unsafe { std::ptr::write_bytes(output, 0, samples) };
            }
        }
    }
    let status = s.status.get();
    // SAFETY: release fence ensures output samples are visible before `completed`.
    unsafe {
        std::ptr::write_volatile(&raw mut (*status).result, result);
        fence(Ordering::Release);
        std::ptr::write_volatile(&raw mut (*status).completed, ticket);
    }
    if s.asynchronous {
        s.blocks.complete(input);
    }
}

#[cfg(test)]
#[test]
fn level_is_the_response_gain_the_bypass_keeps() {
    // A unit impulse is 0.5 in every bin; two of them a quarter as strong.
    for (partitions, bin, level) in [(1, 0.5, 1.0), (1, 0.125, 0.25), (4, 0.25, 1.0)] {
        let ir: Vec<f32> = (0..partitions * conv::BLOCK).flat_map(|_| [bin, 0.0]).collect();
        let c = conv::Convolver::new(&ir).unwrap();
        assert_eq!(c.partitions(), partitions);
        assert!((c.level() - level).abs() < 1e-6, "{}", c.level());
    }
}

#[cfg(test)]
#[test]
fn bypass_gain_defaults_to_the_response_level() {
    // Unset or empty: compensate by the response's level (the default).
    for spec in [None, Some(""), Some("  "), Some("auto")] {
        assert_eq!(bypass_gain_for(spec, 3.0), 3.0, "{spec:?}");
    }
    // A flat or missing response level changes nothing.
    assert_eq!(bypass_gain_for(None, 1.0), 1.0);
    assert_eq!(bypass_gain_for(None, 0.0), 1.0);
    // Opt-out and unreadable values keep the plain dry passthrough.
    for spec in [Some("off"), Some("OFF"), Some("loud"), Some("NaN")] {
        assert_eq!(bypass_gain_for(spec, 3.0), 1.0, "{spec:?}");
    }
    assert!((bypass_gain_for(Some("6"), 1.0) - 1.9953).abs() < 1e-3);
    assert!((bypass_gain_for(Some("-6 dB"), 1.0) - 0.5012).abs() < 1e-3);
    assert!((bypass_gain_for(Some("100"), 1.0) - 15.8489).abs() < 1e-3, "clamped to +24 dB");
    assert_eq!(bypass_gain_for(Some("auto"), 2.5), 2.5);
    // `auto` never goes past +12 dB (it was +24 dB), nor under -24 dB.
    assert_eq!(bypass_gain_for(Some("AUTO"), 1000.0), AUTO_GAIN_MAX);
    assert_eq!(bypass_gain_for(None, 16.0), AUTO_GAIN_MAX);
    assert_eq!(bypass_gain_for(Some("auto"), 1e-6), AUTO_GAIN_MIN);
    assert!((20.0 * AUTO_GAIN_MAX.log10() - 12.0).abs() < 1e-4);
    assert!((bypass_gain_for(Some("auto"), 3.9) - 3.9).abs() < 1e-6, "under the ceiling: untouched");
    // `off` is still the plain passthrough whatever the level.
    assert_eq!(bypass_gain_for(Some("off"), 1000.0), 1.0);
    assert_eq!(bypass_gain_for(Some("auto"), f32::NAN), 1.0);
    assert_eq!(bypass_gain_for(Some("auto"), 0.0), 1.0);
}

#[cfg(test)]
#[test]
fn dry_passthrough_keeps_the_gain_ramp() {
    let input = [1.0f32; 4];
    let mut out = [0.0f32; 4];
    dry_passthrough(&input, &mut out, [0.0, 1.0]);
    assert_eq!(out, [0.0, 0.25, 0.5, 0.75]);
    dry_passthrough(&input, &mut out, [2.0, 2.0]);
    assert_eq!(out, [2.0; 4]);
}

/// Manual: what the reverb costs a DSP worker, `cargo test --profile amd -p
/// bogdy-hle reverb_cost -- --ignored --nocapture`.
#[cfg(test)]
#[test]
#[ignore = "timing, run by hand"]
fn reverb_cost() {
    for partitions in [47, 141, 235] {
        let ir: Vec<f32> = (0..partitions * 2 * conv::BLOCK).map(|i| (i % 97) as f32 * 1e-5).collect();
        let mut c = conv::Convolver::new(&ir).unwrap();
        let input: [f32; conv::BLOCK] = std::array::from_fn(|i| (i % 13) as f32 * 0.01);
        let mut output = [0.0; conv::BLOCK];
        let start = std::time::Instant::now();
        for _ in 0..500 {
            c.process(std::hint::black_box(&input), [1.0, 1.0], &mut output);
            std::hint::black_box(&output);
        }
        let us = start.elapsed().as_secs_f64() * 1e6 / 500.0;
        // Four streams, a block of each every 1024 / 48000 s.
        println!("{partitions} partitions: {us:.0} us per block, {:.2}% of one core for 4 streams", us * 4.0 / 21_333.0 * 100.0);
    }
}

#[cfg(test)]
#[test]
fn full_stream_parks_until_one_completion_and_drains_after_the_last() {
    use std::sync::{Arc, mpsc};
    use std::time::Instant;

    const TIMEOUT: Duration = Duration::from_secs(2);
    let blocks = Arc::new(Blocks::default());
    let wait_for_park = |expected| {
        let start = Instant::now();
        loop {
            let state = blocks.state.lock().unwrap();
            assert_eq!(state.in_flight, expected);
            if state.waiters == 1 {
                break;
            }
            drop(state);
            assert!(start.elapsed() < TIMEOUT, "waiter did not park");
            std::thread::yield_now();
        }
    };

    let mut first = blocks.reserve(true, 1).unwrap();
    first.push(0.25);
    assert!(blocks.reserve(false, 2).is_none());
    let (sent, received) = mpsc::channel();
    let producer = Arc::clone(&blocks);
    let submit = std::thread::spawn(move || sent.send(producer.reserve(true, 3)).unwrap());
    wait_for_park(2);
    blocks.complete(Some(first));
    let third = received.recv_timeout(TIMEOUT).unwrap().unwrap();
    submit.join().unwrap();
    assert_eq!(third, [0.25]);
    assert_eq!(blocks.state.lock().unwrap().in_flight, 2);

    // A command without a copy still releases its slot. Teardown must wait
    // for the remaining command before the owner can reclaim the stream.
    blocks.complete(None);
    let (sent, received) = mpsc::channel();
    let owner = Arc::clone(&blocks);
    let deactivate = std::thread::spawn(move || {
        owner.drain();
        sent.send(()).unwrap();
    });
    wait_for_park(1);
    blocks.complete(Some(third));
    received.recv_timeout(TIMEOUT).unwrap();
    deactivate.join().unwrap();
    let state = blocks.state.lock().unwrap();
    assert_eq!((state.in_flight, state.waiters), (0, 0));
}

#[cfg(test)]
#[test]
fn in_place_convolution_silences_only_invalid_samples_across_blocks() {
    let mut dsp = Dsp {
        max_streams: 1,
        active: Mutex::new(0),
    };
    let mut ir = vec![0.0; 4 * conv::BLOCK];
    ir[0] = 0.75;
    ir[2 * conv::BLOCK] = -0.25;
    let mut reference = conv::Convolver::new(&ir).unwrap();
    let desc = StreamDesc {
        kind: CONVOLUTION,
        options: 0,
        frames: conv::BLOCK as u32,
        channels: 1,
        ir_floats: ir.len() as u32,
        ir: ir.as_ptr(),
    };
    let mut status = std::ptr::null();
    let mut stream = std::ptr::null_mut();
    assert_eq!(
        XDspActivate(&mut dsp, &desc, &mut status, &mut stream),
        S_OK
    );
    // Tests submit synchronously. Check the damaged block, its reverb tail
    // and the first block after the two-partition ring has wrapped.
    for block in 0..3 {
        let mut samples = [0.0; conv::BLOCK];
        if block == 0 {
            samples[23] = 1.0;
        }
        let gains = [0.5, 1.0];
        let mut expected = [0.0; conv::BLOCK];
        reference.process(&samples, gains, &mut expected);
        if block == 0 {
            samples[0] = f32::NAN;
            samples[99] = f32::INFINITY;
            samples[conv::BLOCK - 1] = f32::NEG_INFINITY;
        }
        let buffer = samples.as_mut_ptr();
        let command = Command {
            gains,
            input: buffer,
            output: buffer,
            reserved: 0,
        };
        let mut ticket = 0;
        assert_eq!(XDspSubmitCommand(stream, &command, &mut ticket), S_OK);
        assert_eq!(ticket, block + 1);
        assert_eq!(samples, expected);
        assert_eq!(samples.iter().any(|&x| x != 0.0), block < 2);
    }
    assert_eq!(XDspDeactivate(stream), S_OK);
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dsp",
        dlls: &["chad.dll"],
        exports: vec![
            hle_export!(XDspConnectWithMaximumStreamLimit),
            hle_export!(XDspDisconnect),
            hle_export!(XDspActivate),
            hle_export!(XDspDeactivate),
            hle_export!(XDspSubmitCommand),
        ],
    }
}

/// VIctory Bogdy (launcher option): `BOGDY_REVERB_BYPASS=1` (opt-in, default 0 = the
/// convolution is computed): a convolution stream passes its dry input through with the
/// command's gain ramp instead (port of upstream 355755b7 #2023): no reverb CPU on the
/// title's thread, but TVs, phones and rooms sound dry.
fn reverb_bypass() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = bogdy_core::switches::var("BOGDY_REVERB_BYPASS")
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"));
        if on {
            tracing::info!("audio DSP: convolution reverb bypassed, dry input passed through (BOGDY_REVERB_BYPASS=1)");
        }
        on
    })
}

/// The range the `auto` gain stays in: -24 dB to +12 dB. The dry passthrough has no limiter after
/// it, so a gain read off a weak response (up to 16x, +24 dB, before) could clip a loud voice; a
/// gain a player asks for in decibels is theirs and keeps its own range.
const AUTO_GAIN_MIN: f32 = 0.0625;
const AUTO_GAIN_MAX: f32 = 3.981_071_7; // 10^(12/20)

/// Only with the bypass on: `BOGDY_REVERB_BYPASS_GAIN` scales the dry passthrough so a phone or TV
/// does not come back quieter than through the real convolution (issue 6, low call volume).
/// Unset or empty = `auto` = the loaded response's own level ([`conv::Convolver::level`]); a number =
/// decibels (-24..=24); `off` = 1.0 (the plain dry passthrough of V2.4/V2.5). Unreadable = 1.0.
fn bypass_gain_for(spec: Option<&str>, response_level: f32) -> f32 {
    let spec = spec.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("auto");
    if spec.eq_ignore_ascii_case("off") {
        return 1.0;
    }
    if spec.eq_ignore_ascii_case("auto") {
        return if response_level.is_finite() && response_level > 0.0 {
            response_level.clamp(AUTO_GAIN_MIN, AUTO_GAIN_MAX)
        } else {
            1.0
        };
    }
    match spec.trim_end_matches(|c: char| c.eq_ignore_ascii_case(&'b') || c.eq_ignore_ascii_case(&'d')).trim().parse::<f32>() {
        Ok(db) if db.is_finite() => 10f32.powf(db.clamp(-24.0, 24.0) / 20.0),
        _ => 1.0,
    }
}

fn reverb_bypass_gain(response_level: f32) -> f32 {
    static SPEC: OnceLock<Option<String>> = OnceLock::new();
    let spec = SPEC.get_or_init(|| bogdy_core::switches::var("BOGDY_REVERB_BYPASS_GAIN"));
    let gain = bypass_gain_for(spec.as_deref(), response_level);
    if (gain - 1.0).abs() > f32::EPSILON {
        static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !LOGGED.swap(true, Ordering::Relaxed) {
            tracing::info!(gain, "audio DSP: bypass passthrough scaled (BOGDY_REVERB_BYPASS_GAIN)");
        }
    }
    gain
}

/// Dry bypass of a convolution stream, with the command's gain ramp.
fn dry_passthrough(input: &[f32], output: &mut [f32], gains: [f32; 2]) {
    let n = output.len().min(input.len());
    let step = (gains[1] - gains[0]) / n.max(1) as f32;
    for i in 0..n {
        output[i] = input[i] * (gains[0] + step * i as f32);
    }
}