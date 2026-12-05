//! GPU load, temperature and memory read straight from the NVIDIA driver (NVML).

use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::Nvml;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuSample {
    pub percent: Option<f64>,
    pub temp_c: Option<f64>,
    pub mem_used_mib: Option<u64>,
    pub mem_total_mib: Option<u64>,
}

pub type GpuRead = Box<dyn FnMut() -> Option<GpuSample> + Send>;

const MIB: u64 = 1024 * 1024;

/// Reads the first GPU. Without an NVIDIA driver it always returns `None`.
pub fn nvml_reader() -> GpuRead {
    let nvml = Nvml::init()
        .map_err(|e| log::info!("NVML unavailable: {e}"))
        .ok();
    Box::new(move || {
        let device = nvml.as_ref()?.device_by_index(0).ok()?;
        let memory = device.memory_info().ok();
        Some(GpuSample {
            percent: device.utilization_rates().ok().map(|u| f64::from(u.gpu)),
            temp_c: device
                .temperature(TemperatureSensor::Gpu)
                .ok()
                .map(f64::from),
            mem_used_mib: memory.as_ref().map(|m| m.used / MIB),
            mem_total_mib: memory.as_ref().map(|m| m.total / MIB),
        })
    })
}
