//! The tracking pipeline: raw [`PoseSource`] → [`Filter`] → [`Mapper`]
//! (centering + curves) → every [`Output`], on its own thread, controlled
//! through [`PipelineHandle`].

pub mod profile;

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rt_camera::types::cid;
use rt_core::{Filter, Output, Pose, PoseSource, Result, TimedPose};
use rt_mapping::{Mapper, MappingConfig};
use rt_tracker_pt::{GOOD_CONFIDENCE, PointTracker, PointTrackerConfig};

use profile::ModelConfig;
pub use profile::Profile;
pub use rt_tracker_pt::{PreviewFrame, PreviewHandle};

/// Problems that do not stop the pipeline.
#[derive(Default)]
struct Diagnostics {
    /// Outputs that could not be opened.
    startup: Vec<String>,
    /// The current pose source error; cleared when the source recovers.
    source: Option<String>,
    /// Why the last [`SourceCommand`] had no effect.
    command: Option<String>,
    /// Outputs whose last write failed, by output index.
    write: Vec<Option<String>>,
}

impl Diagnostics {
    fn messages(&self) -> Vec<String> {
        self.startup
            .iter()
            .chain(&self.source)
            .chain(&self.command)
            .chain(self.write.iter().flatten())
            .cloned()
            .collect()
    }
}

/// Writes the final pose into the shared pose file ([`rt_shm`]).
pub struct ShmOutput(rt_shm::Writer);

impl ShmOutput {
    pub fn create(path: &std::path::Path) -> Result<Self> {
        Ok(Self(rt_shm::Writer::create(path)?))
    }
}

impl Output for ShmOutput {
    fn name(&self) -> &str {
        "shm"
    }
    fn write(&mut self, pose: &Pose) -> Result<()> {
        self.0.write(pose, rt_shm::FLAG_TRACKING);
        Ok(())
    }
}

/// Consecutive good, steady poses needed before the centre is taken.
const CENTER_FRAMES: u32 = 10;
/// Spread allowed within those, degrees and cm.
const CENTER_JITTER_DEG: f64 = 4.0;
const CENTER_JITTER_CM: f64 = 3.0;

/// Collects the poses that make up the next centre.
#[derive(Default)]
struct Centering {
    first: Pose,
    sum: [f64; 6],
    count: u32,
}

impl Centering {
    /// The centre, once enough good poses have arrived in a row.
    fn add(&mut self, sample: Option<&TimedPose>) -> Option<Pose> {
        let Some(s) = sample.filter(|s| s.confidence >= GOOD_CONFIDENCE) else {
            self.count = 0;
            return None;
        };
        let steady = (0..6).all(|i| {
            let limit = if i < 3 {
                CENTER_JITTER_DEG
            } else {
                CENTER_JITTER_CM
            };
            (s.pose.0[i] - self.first.0[i]).abs() <= limit
        });
        if self.count == 0 || !steady {
            *self = Self {
                first: s.pose,
                sum: [0.0; 6],
                count: 0,
            };
        }
        for (sum, v) in self.sum.iter_mut().zip(s.pose.0) {
            *sum += v;
        }
        self.count += 1;
        (self.count >= CENTER_FRAMES).then(|| {
            let mean = self.sum.map(|v| v / f64::from(self.count));
            self.count = 0;
            Pose(mean)
        })
    }
}

/// Who decides the camera exposure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExposureMode {
    /// The point tracker adjusts it to the LEDs.
    Led,
    /// The camera's own auto exposure.
    Camera,
    /// A fixed value in device units.
    Manual(i32),
}

/// Settings of the running pose source.
#[derive(Debug, Clone, PartialEq)]
pub enum SourceCommand {
    /// A V4L2 control, clamped to the device's range.
    SetCameraControl {
        id: u32,
        value: i64,
    },
    SetExposure(ExposureMode),
    SetTrackerConfig(PointTrackerConfig),
    SetModel(ModelConfig),
}

fn apply_source(source: &mut dyn PoseSource, cmd: SourceCommand) -> Result<()> {
    let tracker = source
        .as_any_mut()
        .and_then(|a| a.downcast_mut::<PointTracker>())
        .ok_or_else(|| rt_core::Error::Unsupported("this input has no camera settings".into()))?;
    match cmd {
        SourceCommand::SetCameraControl { id, value } => {
            tracker.source_mut().set_control(id, value)?;
        }
        SourceCommand::SetExposure(mode) => {
            tracker.set_auto_exposure(mode == ExposureMode::Led);
            let camera = tracker.source_mut();
            match mode {
                ExposureMode::Camera => camera.set_control(cid::EXPOSURE_AUTO, 0)?,
                // 1 is V4L2_EXPOSURE_MANUAL.
                ExposureMode::Led => camera.set_control(cid::EXPOSURE_AUTO, 1)?,
                ExposureMode::Manual(value) => {
                    camera.set_control(cid::EXPOSURE_AUTO, 1)?;
                    camera.set_control(cid::EXPOSURE_ABSOLUTE, value.into())?;
                }
            }
        }
        SourceCommand::SetTrackerConfig(config) => tracker.set_config(config),
        SourceCommand::SetModel(model) => tracker.set_model(model.build()),
    }
    Ok(())
}

pub enum Command {
    /// Change the running source; ignored, with a diagnostic, if it cannot.
    Source(SourceCommand),
    /// Take a new zero reference once the pose is good and steady.
    Center,
    /// Enable/disable output (disabled sends the neutral pose).
    SetEnabled(bool),
    ToggleEnabled,
    /// Hold the current output pose.
    SetFrozen(bool),
    ToggleFrozen,
    SetMapping(Box<MappingConfig>),
    SetFilter(Box<dyn Filter>),
    Stop,
}

/// Snapshot of the pipeline for UIs.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Status {
    pub raw: Pose,
    pub output: Pose,
    pub tracking: bool,
    /// The source's trust in `raw`, 0..=1.
    pub confidence: f32,
    /// Waiting for a good, steady pose to take as the centre.
    pub centre_pending: bool,
    pub enabled: bool,
    pub frozen: bool,
    /// Poses per second from the source (smoothed).
    pub rate_hz: f64,
    /// Source pose timestamp → outputs written.
    pub latency: Duration,
}

pub struct Pipeline {
    source: Box<dyn PoseSource>,
    filter: Box<dyn Filter>,
    mapper: Mapper,
    outputs: Vec<Box<dyn Output>>,
    preview: Option<PreviewHandle>,
    diagnostics: Diagnostics,
}

impl Pipeline {
    pub fn new(
        source: Box<dyn PoseSource>,
        filter: Box<dyn Filter>,
        mapping: MappingConfig,
        outputs: Vec<Box<dyn Output>>,
    ) -> Self {
        Self {
            source,
            filter,
            mapper: Mapper::new(mapping),
            outputs,
            preview: None,
            diagnostics: Diagnostics::default(),
        }
    }

    pub fn from_profile(profile: &Profile) -> Result<Self> {
        let (source, preview) = profile.build_input_with_preview()?;
        let (outputs, failures) = profile.build_outputs_reported();
        let mut pipeline = Self::new(
            source,
            rt_filter::build(&profile.filter),
            profile.mapping.clone(),
            outputs,
        );
        pipeline.preview = preview;
        pipeline.diagnostics.startup = failures;
        Ok(pipeline)
    }

    /// Start the pipeline thread.
    pub fn spawn(mut self) -> Result<PipelineHandle> {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status {
            enabled: true,
            centre_pending: true,
            ..Default::default()
        }));
        let st = status.clone();
        let preview = self.preview.take();
        let mut diag = std::mem::take(&mut self.diagnostics);
        diag.write = vec![None; self.outputs.len()];
        let diagnostics = Arc::new(Mutex::new(diag));
        let shared = diagnostics.clone();
        let thread = std::thread::Builder::new()
            .name("rustytrack-pipeline".into())
            .spawn(move || self.run(rx, st, shared))?;
        Ok(PipelineHandle {
            tx,
            status,
            diagnostics,
            preview,
            thread: Some(thread),
        })
    }

    fn run(
        mut self,
        rx: Receiver<Command>,
        status: Arc<Mutex<Status>>,
        diagnostics: Arc<Mutex<Diagnostics>>,
    ) -> Result<()> {
        self.source.start()?;
        // Local flags so the lock is only taken when something changes.
        let mut source_failed = false;
        let mut write_failed = vec![false; self.outputs.len()];
        let mut st = Status {
            enabled: true,
            centre_pending: true,
            ..Default::default()
        };
        let mut centering = Centering::default();
        // Nothing is mapped until there is a centre to map against.
        let mut centred = false;
        let mut last_ts: Option<Instant> = None;
        let mut last_out = Pose::ZERO;

        loop {
            loop {
                match rx.try_recv() {
                    Ok(Command::Stop) | Err(TryRecvError::Disconnected) => {
                        self.source.stop()?;
                        return Ok(());
                    }
                    Ok(Command::Source(cmd)) => {
                        let error = apply_source(self.source.as_mut(), cmd)
                            .err()
                            .map(|e| format!("setting not applied: {e}"));
                        if let Some(e) = &error {
                            log::warn!("{e}");
                        }
                        if let Ok(mut d) = diagnostics.lock() {
                            d.command = error;
                        }
                    }
                    Ok(cmd) => self.apply(cmd, &mut st, &mut centering),
                    Err(TryRecvError::Empty) => break,
                }
            }

            let sample = match self.source.poll(Duration::from_millis(50)) {
                Ok(s) => {
                    if source_failed {
                        source_failed = false;
                        if let Ok(mut d) = diagnostics.lock() {
                            d.source = None;
                        }
                    }
                    s
                }
                Err(rt_core::Error::Timeout) => None,
                Err(e) => {
                    log::error!("pose source: {e}");
                    source_failed = true;
                    if let Ok(mut d) = diagnostics.lock() {
                        d.source = Some(format!("input: {e}"));
                    }
                    std::thread::sleep(Duration::from_millis(250));
                    None
                }
            };

            st.tracking = sample.is_some();
            st.confidence = sample.map_or(0.0, |s| s.confidence);
            if st.centre_pending
                && let Some(centre) = centering.add(sample.as_ref())
            {
                self.mapper.center(&centre);
                st.centre_pending = false;
                centred = true;
            }
            if let Some(tp) = sample {
                let dt = last_ts.map_or(1.0 / 60.0, |t| {
                    tp.timestamp.saturating_duration_since(t).as_secs_f64()
                });
                last_ts = Some(tp.timestamp);
                if dt > 0.0 {
                    st.rate_hz = st.rate_hz * 0.9 + 0.1 / dt;
                }
                st.raw = tp.pose;
                let filtered = self.filter.filter(&tp.pose, dt.max(1e-4));
                if centred && !st.frozen {
                    last_out = self.mapper.map(&filtered);
                }
            }

            // Keep writing while lost so outputs hold the last pose.
            let out = if st.enabled { last_out } else { Pose::ZERO };
            for (i, (o, failed)) in self.outputs.iter_mut().zip(&mut write_failed).enumerate() {
                let message = match o.write(&out) {
                    Ok(()) if *failed => None,
                    Ok(()) => continue,
                    Err(e) => {
                        log::debug!("output {}: {e}", o.name());
                        if *failed {
                            continue;
                        }
                        Some(format!("output {}: {e}", o.name()))
                    }
                };
                *failed = message.is_some();
                if let Ok(mut d) = diagnostics.lock() {
                    d.write[i] = message;
                }
            }
            st.output = out;
            if let Some(ts) = last_ts {
                st.latency = ts.elapsed();
            }
            if let Ok(mut s) = status.lock() {
                *s = st;
            }
        }
    }

    fn apply(&mut self, cmd: Command, st: &mut Status, centering: &mut Centering) {
        match cmd {
            Command::Center => {
                st.centre_pending = true;
                *centering = Centering::default();
            }
            Command::SetEnabled(e) => st.enabled = e,
            Command::ToggleEnabled => st.enabled = !st.enabled,
            Command::SetFrozen(f) => st.frozen = f,
            Command::ToggleFrozen => st.frozen = !st.frozen,
            Command::SetMapping(m) => self.mapper.set_config(*m),
            Command::SetFilter(f) => self.filter = f,
            Command::Stop | Command::Source(_) => unreachable!("handled by run loop"),
        }
    }
}

pub struct PipelineHandle {
    tx: Sender<Command>,
    status: Arc<Mutex<Status>>,
    diagnostics: Arc<Mutex<Diagnostics>>,
    preview: Option<PreviewHandle>,
    thread: Option<JoinHandle<Result<()>>>,
}

/// Forwards global hotkey events to a pipeline; dropping it unbinds.
pub struct HotkeyBinding {
    _hotkeys: rt_hotkeys::Hotkeys,
}

/// Map a hotkey event to a pipeline command.
pub fn hotkey_command(ev: rt_hotkeys::HotkeyEvent) -> Option<Command> {
    use rt_hotkeys::Action;
    match (ev.action, ev.pressed) {
        (Action::ZeroHold, p) => Some(Command::SetEnabled(!p)),
        (_, false) => None,
        (Action::Center, true) => Some(Command::Center),
        (Action::Toggle, true) => Some(Command::ToggleEnabled),
        (Action::Freeze, true) => Some(Command::ToggleFrozen),
    }
}

impl PipelineHandle {
    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    /// Start listening for `bindings` and forward them to this pipeline.
    /// Returns `Ok(None)` when there are no bindings.
    pub fn bind_hotkeys(&self, bindings: &[rt_hotkeys::Binding]) -> Result<Option<HotkeyBinding>> {
        if bindings.is_empty() {
            return Ok(None);
        }
        let (hotkeys, rx) = rt_hotkeys::Hotkeys::start(bindings.to_vec())?;
        let tx = self.tx.clone();
        std::thread::Builder::new()
            .name("rustytrack-hotkeys".into())
            .spawn(move || {
                // Ends when the listener stops and drops its sender.
                for ev in rx {
                    if let Some(cmd) = hotkey_command(ev)
                        && tx.send(cmd).is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(Some(HotkeyBinding { _hotkeys: hotkeys }))
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| *s).unwrap_or_default()
    }

    /// Current non-fatal problems: skipped outputs, input and output errors.
    pub fn diagnostics(&self) -> Vec<String> {
        self.diagnostics
            .lock()
            .map(|d| d.messages())
            .unwrap_or_default()
    }

    /// The camera preview, if the input has one.
    pub fn preview(&self) -> Option<PreviewHandle> {
        self.preview.clone()
    }

    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Stop and join; returns the pipeline thread's result.
    pub fn stop(mut self) -> Result<()> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> Result<()> {
        let _ = self.tx.send(Command::Stop);
        match self.thread.take().map(|t| t.join()) {
            Some(Ok(r)) => r,
            Some(Err(_)) => Err(rt_core::Error::Other("pipeline thread panicked".into())),
            None => Ok(()),
        }
    }
}

impl Drop for PipelineHandle {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scripted(Arc<Mutex<Option<Pose>>>);
    impl PoseSource for Scripted {
        fn name(&self) -> &str {
            "scripted"
        }
        fn start(&mut self) -> Result<()> {
            Ok(())
        }
        fn stop(&mut self) -> Result<()> {
            Ok(())
        }
        fn poll(&mut self, _: Duration) -> Result<Option<TimedPose>> {
            std::thread::sleep(Duration::from_millis(2));
            Ok((*self.0.lock().unwrap()).map(|pose| TimedPose {
                pose,
                timestamp: Instant::now(),
                confidence: 1.0,
            }))
        }
    }

    struct Capture(Arc<Mutex<Pose>>);
    impl Output for Capture {
        fn name(&self) -> &str {
            "capture"
        }
        fn write(&mut self, pose: &Pose) -> Result<()> {
            *self.0.lock().unwrap() = *pose;
            Ok(())
        }
    }

    struct Identity;
    impl Filter for Identity {
        fn filter(&mut self, p: &Pose, _: f64) -> Pose {
            *p
        }
        fn reset(&mut self) {}
    }

    fn wait_for(cond: impl Fn() -> bool) {
        let start = Instant::now();
        while !cond() {
            assert!(start.elapsed() < Duration::from_secs(2), "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    struct Flaky(Arc<Mutex<bool>>);
    impl PoseSource for Flaky {
        fn name(&self) -> &str {
            "flaky"
        }
        fn start(&mut self) -> Result<()> {
            Ok(())
        }
        fn stop(&mut self) -> Result<()> {
            Ok(())
        }
        fn poll(&mut self, _: Duration) -> Result<Option<TimedPose>> {
            std::thread::sleep(Duration::from_millis(2));
            if *self.0.lock().unwrap() {
                Err(rt_core::Error::Device("unplugged".into()))
            } else {
                Ok(None)
            }
        }
    }

    struct Broken;
    impl Output for Broken {
        fn name(&self) -> &str {
            "broken"
        }
        fn write(&mut self, _: &Pose) -> Result<()> {
            Err(rt_core::Error::Other("nope".into()))
        }
    }

    #[test]
    fn diagnostics_report_source_and_output_errors() {
        let failing = Arc::new(Mutex::new(true));
        let h = Pipeline::new(
            Box::new(Flaky(failing.clone())),
            Box::new(Identity),
            MappingConfig::default(),
            vec![Box::new(Broken)],
        )
        .spawn()
        .unwrap();
        wait_for(|| h.diagnostics().len() == 2);
        assert!(h.diagnostics()[0].contains("unplugged"));
        assert!(h.diagnostics()[1].contains("broken"));
        *failing.lock().unwrap() = false;
        wait_for(|| h.diagnostics().len() == 1);
    }

    #[test]
    fn diagnostics_report_unbuildable_outputs() {
        let profile = Profile {
            input: profile::InputConfig::Udp(rt_udp::UdpInputConfig {
                bind: "127.0.0.1:0".into(),
            }),
            outputs: vec![profile::OutputConfig::Udp(rt_udp::UdpOutputConfig {
                address: "not an address".into(),
            })],
            ..Default::default()
        };
        let h = Pipeline::from_profile(&profile).unwrap().spawn().unwrap();
        assert!(h.preview().is_none());
        assert!(h.diagnostics()[0].starts_with("UDP output disabled"));
    }

    #[test]
    fn hotkey_mapping() {
        use rt_hotkeys::{Action, HotkeyEvent};
        let ev = |action, pressed| hotkey_command(HotkeyEvent { action, pressed });
        assert!(matches!(ev(Action::Center, true), Some(Command::Center)));
        assert!(ev(Action::Center, false).is_none());
        assert!(matches!(
            ev(Action::ZeroHold, true),
            Some(Command::SetEnabled(false))
        ));
        assert!(matches!(
            ev(Action::ZeroHold, false),
            Some(Command::SetEnabled(true))
        ));
    }

    #[test]
    fn centre_is_not_taken_from_garbage() {
        let tp = |yaw, confidence| TimedPose {
            pose: Pose::new(yaw, 0.0, 0.0, 0.0, 0.0, -60.0),
            timestamp: Instant::now(),
            confidence,
        };
        let mut c = Centering::default();
        // Low confidence, jumping poses and gaps never qualify.
        for i in 0..50 {
            assert_eq!(c.add(Some(&tp(5.0, 0.3))), None);
            let jumpy = if i % 2 == 0 { -30.0 } else { 30.0 };
            assert_eq!(c.add(Some(&tp(jumpy, 1.0))), None);
        }
        for _ in 0..CENTER_FRAMES - 1 {
            assert_eq!(c.add(Some(&tp(5.0, 1.0))), None);
        }
        assert_eq!(c.add(None), None);
        for i in 0..CENTER_FRAMES {
            let got = c.add(Some(&tp(5.0, 0.9)));
            assert_eq!(
                got.map(|p| p.yaw()),
                (i + 1 == CENTER_FRAMES).then_some(5.0)
            );
        }
    }

    #[test]
    fn centers_on_steady_pose_then_tracks_and_controls() {
        let input = Arc::new(Mutex::new(Some(Pose::new(10.0, 0.0, 0.0, 1.0, 2.0, -60.0))));
        let out = Arc::new(Mutex::new(Pose::new(9.0, 9.0, 9.0, 9.0, 9.0, 9.0)));
        let h = Pipeline::new(
            Box::new(Scripted(input.clone())),
            Box::new(Identity),
            MappingConfig::default(),
            vec![Box::new(Capture(out.clone()))],
        )
        .spawn()
        .unwrap();

        // Auto-centred once the pose has been steady.
        wait_for(|| !h.status().centre_pending && h.status().tracking);
        wait_for(|| out.lock().unwrap().0.iter().all(|v| v.abs() < 1e-9));

        *input.lock().unwrap() = Some(Pose::new(30.0, 0.0, 0.0, 1.0, 2.0, -60.0));
        wait_for(|| (out.lock().unwrap().yaw() - 20.0).abs() < 1e-6);
        assert!(h.status().tracking);

        // Lost tracking holds the last pose.
        *input.lock().unwrap() = None;
        wait_for(|| !h.status().tracking);
        assert!((out.lock().unwrap().yaw() - 20.0).abs() < 1e-6);

        // Disabled sends neutral.
        h.send(Command::ToggleEnabled);
        wait_for(|| out.lock().unwrap().yaw() == 0.0);
        h.send(Command::ToggleEnabled);

        // Re-centre.
        *input.lock().unwrap() = Some(Pose::new(30.0, 0.0, 0.0, 1.0, 2.0, -60.0));
        h.send(Command::Center);
        wait_for(|| out.lock().unwrap().yaw().abs() < 1e-6 && h.status().tracking);
        assert!(!h.status().centre_pending);

        h.stop().unwrap();
    }

    /// A camera that shows nothing and records what it is told.
    #[derive(Default)]
    struct FakeCamera {
        log: Arc<Mutex<CameraLog>>,
        buf: Vec<u8>,
    }

    #[derive(Default)]
    struct CameraLog {
        controls: Vec<(u32, i64)>,
        /// Values set by the tracker's auto-exposure.
        auto: Vec<i32>,
        exposure: i32,
        fixed: bool,
    }

    impl rt_core::FrameSource for FakeCamera {
        fn name(&self) -> &str {
            "fake"
        }
        fn start(&mut self) -> Result<()> {
            Ok(())
        }
        fn stop(&mut self) -> Result<()> {
            Ok(())
        }
        fn next_frame(&mut self, _: Duration) -> Result<rt_core::Frame<'_>> {
            std::thread::sleep(Duration::from_millis(1));
            self.buf.resize(64 * 48, 0);
            Ok(rt_core::Frame {
                width: 64,
                height: 48,
                stride: 64,
                format: rt_core::PixelFormat::Gray8,
                data: &self.buf,
                timestamp: Instant::now(),
                sequence: 0,
            })
        }
        fn set_exposure(&mut self, value: i32) -> Result<()> {
            let mut log = self.log.lock().unwrap();
            log.auto.push(value);
            log.exposure = value;
            Ok(())
        }
        fn set_control(&mut self, id: u32, value: i64) -> Result<()> {
            let mut log = self.log.lock().unwrap();
            log.controls.push((id, value));
            if id == cid::EXPOSURE_ABSOLUTE {
                log.exposure = value as i32;
                log.fixed = true;
            } else if id == cid::EXPOSURE_AUTO {
                log.fixed = value != 1;
            }
            Ok(())
        }
        fn exposure_range(&self) -> Option<(i32, i32)> {
            (!self.log.lock().unwrap().fixed).then_some((1, 10_000))
        }
        fn exposure(&self) -> Option<i32> {
            Some(self.log.lock().unwrap().exposure)
        }
    }

    #[test]
    fn source_commands_reach_the_running_tracker() {
        let camera = FakeCamera::default();
        let log = camera.log.clone();
        log.lock().unwrap().exposure = 100;
        let tracker = PointTracker::new(
            Box::new(camera),
            ModelConfig::default().build(),
            PointTrackerConfig::default(),
        );
        let preview = tracker.preview();
        let h = Pipeline::new(
            Box::new(tracker),
            Box::new(Identity),
            MappingConfig::default(),
            Vec::new(),
        )
        .spawn()
        .unwrap();
        let send = |c| h.send(Command::Source(c));
        let auto_count = || log.lock().unwrap().auto.len();
        let settle = || std::thread::sleep(Duration::from_millis(60));
        wait_for(|| auto_count() > 0);

        // Manual stops the tracker's auto exposure.
        send(SourceCommand::SetExposure(ExposureMode::Manual(500)));
        wait_for(|| {
            log.lock()
                .unwrap()
                .controls
                .contains(&(cid::EXPOSURE_ABSOLUTE, 500))
        });
        settle();
        let count = auto_count();
        settle();
        assert_eq!(auto_count(), count);

        // LED mode resumes from the current value.
        send(SourceCommand::SetExposure(ExposureMode::Led));
        wait_for(|| auto_count() > count);
        assert_eq!(log.lock().unwrap().auto[count], 575);

        send(SourceCommand::SetExposure(ExposureMode::Camera));
        wait_for(|| {
            log.lock()
                .unwrap()
                .controls
                .contains(&(cid::EXPOSURE_AUTO, 0))
        });
        send(SourceCommand::SetCameraControl {
            id: cid::GAIN,
            value: 7,
        });
        wait_for(|| log.lock().unwrap().controls.contains(&(cid::GAIN, 7)));

        // Tracker settings: LED auto exposure can be switched off with them.
        send(SourceCommand::SetExposure(ExposureMode::Led));
        send(SourceCommand::SetTrackerConfig(PointTrackerConfig {
            auto_exposure: false,
            ..Default::default()
        }));
        settle();
        let count = auto_count();
        settle();
        assert_eq!(auto_count(), count);

        send(SourceCommand::SetModel(ModelConfig {
            kind: profile::ModelKind::Cap {
                x: 4.0,
                y: 6.0,
                z: 10.0,
            },
            head_offset: [0.0; 3],
        }));
        let mut frame = PreviewFrame::default();
        let start = Instant::now();
        while frame.labels[0] != "apex" {
            preview.copy_into(&mut frame);
            assert!(start.elapsed() < Duration::from_secs(2), "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(h.diagnostics().is_empty());
        h.stop().unwrap();
    }

    #[test]
    fn source_commands_are_reported_when_they_do_not_apply() {
        let h = Pipeline::new(
            Box::new(Scripted(Default::default())),
            Box::new(Identity),
            MappingConfig::default(),
            Vec::new(),
        )
        .spawn()
        .unwrap();
        h.send(Command::Source(SourceCommand::SetExposure(
            ExposureMode::Led,
        )));
        wait_for(|| {
            h.diagnostics()
                .iter()
                .any(|d| d.contains("no camera settings"))
        });
    }
}
