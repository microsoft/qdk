// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use bytemuck::{bytes_of, cast_slice, from_bytes};
use wgpu::{
    Adapter, BindGroup, BindGroupEntry, BindGroupLayout, Buffer, BufferDescriptor, BufferUsages,
    CommandBuffer, CommandEncoder, ComputePipeline, ComputePipelineDescriptor, Device, PollType,
    Queue,
};

use crate::{
    gpu_context::RunParams,
    shader_types::{
        DiagnosticsData, MAX_QUBIT_COUNT, MAX_QUBITS_PER_WORKGROUP, THREADS_PER_WORKGROUP,
        Uniforms, WorkgroupCollationBuffer,
    },
};

// Checks if the given adapter is unsupported due to known issues with DX12 on Adreno X1.
// SPIKE: public, so that the GPU resumer example's `adapters` mode can mark it.
#[must_use]
pub fn is_unsupported_adapter(info: &wgpu::AdapterInfo) -> bool {
    info.backend == wgpu::Backend::Dx12 && info.name.to_lowercase().contains("adreno(tm) x1")
}

/// SPIKE: whether adapters whose storage bindings hold only 128 MiB are
/// accepted, with every buffer capped at 128 MiB (states up to 24 qubits).
/// GL adapters need it (`QDK_GPU_ALLOW_GL`), and so does the Adreno X1 on
/// Vulkan, whose driver reports 128 MiB (`QDK_GPU_ALLOW_128MIB_BINDINGS`).
#[must_use]
pub fn small_bindings_allowed() -> bool {
    std::env::var_os("QDK_GPU_ALLOW_GL").is_some()
        || std::env::var_os("QDK_GPU_ALLOW_128MIB_BINDINGS").is_some()
}

/// SPIKE: `QDK_GPU_BACKEND` (`vulkan`, `dx12`, `metal` or `gl`) restricts
/// the adapter search to one backend, so that a comparison runs every
/// simulator on the same one. Unset, every backend the search allows is
/// considered.
fn backend_restriction() -> Result<Option<(String, wgpu::Backends)>, String> {
    let Ok(name) = std::env::var("QDK_GPU_BACKEND") else {
        return Ok(None);
    };
    let name = name.to_ascii_lowercase();
    let backends = match name.as_str() {
        "vulkan" => wgpu::Backends::VULKAN,
        "dx12" => wgpu::Backends::DX12,
        "metal" => wgpu::Backends::METAL,
        "gl" => wgpu::Backends::GL,
        _ => {
            return Err(format!(
                "QDK_GPU_BACKEND={name}: expected vulkan, dx12, metal or gl"
            ));
        }
    };
    Ok(Some((name, backends)))
}

#[derive(Debug, Default)]
pub struct GpuResources {
    adapter: Option<Adapter>,
    device: Option<Device>,
    bind_group_layout: Option<BindGroupLayout>,
    dbg_capture: bool,
    queue: Option<Queue>,
    device_resources: GpuDeviceResources,
}

// Resources that depend on the device and need to be recreated if the device is recreated
#[derive(Debug)]
struct GpuDeviceResources {
    pub kernels: Option<GpuKernels>,
    pub bind_group: Option<BindGroup>,
    pub bound_buffers: Vec<BufferBinding>,
}
#[derive(Debug)]
pub struct GpuKernels {
    pub init_op: ComputePipeline,
    pub prepare_op: ComputePipeline,
    pub execute_op: ComputePipeline,
    pub interpret_classical: ComputePipeline,
}

#[derive(Debug)]
struct BufferBinding {
    pub name: &'static str,
    pub is_uniform: bool,
    pub read_only: bool,
    pub usage: BufferUsages,
    pub buffer: Option<Buffer>,
}

// Keep the below in sync with the shader bindings in simulator.wgsl
const WORKGROUP_COLLATION_BUF_IDX: usize = 0;
const SHOT_STATE_BUF_IDX: usize = 1;
const OPS_BUF_IDX: usize = 2;
const STATE_VECTOR_BUF_IDX: usize = 3;
const RESULTS_BUF_IDX: usize = 4;
const DIAGNOSTICS_BUF_IDX: usize = 5;
const UNIFORM_BUF_IDX: usize = 6;
// Both base and adaptive layouts use binding 7 for BatchData (noise tables + entries,
// and additionally the adaptive program in the adaptive layout).
const BATCH_DATA_BUF_IDX: usize = 7;

impl Default for GpuDeviceResources {
    fn default() -> Self {
        GpuDeviceResources {
            kernels: None,
            bind_group: None,
            bound_buffers: vec![
                BufferBinding {
                    name: "WorkgroupCollation",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE,
                    buffer: None,
                },
                BufferBinding {
                    name: "ShotState",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE,
                    buffer: None,
                },
                BufferBinding {
                    name: "Ops",
                    is_uniform: false,
                    read_only: true,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                    buffer: None,
                },
                BufferBinding {
                    name: "StateVector",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE,
                    buffer: None,
                },
                BufferBinding {
                    name: "Results",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
                    buffer: None,
                },
                BufferBinding {
                    name: "Diagnostics",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
                    buffer: None,
                },
                BufferBinding {
                    name: "Uniforms",
                    is_uniform: true,
                    read_only: false,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    buffer: None,
                },
                // BatchData: noise tables + noise entries
                BufferBinding {
                    name: "BatchData",
                    is_uniform: false,
                    read_only: true,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                    buffer: None,
                },
            ],
        }
    }
}

impl GpuDeviceResources {
    #[allow(clippy::too_many_lines)]
    fn adaptive() -> Self {
        Self {
            kernels: None,
            bind_group: None,
            // --------------------------------------------------------------
            // Bind group layout: 8 bindings in @group(0)
            // --------------------------------------------------------------
            // Bindings 0-6:  quantum ops (ops, state vector, results, noise, etc.)
            // Binding  7:    BatchData (noise tables + noise entries + program)
            // Interpreter state and registers are embedded in ShotData (binding 1).
            // The termination counter is stored in the diagnostics buffer (binding 5).
            // Output record values reuse the Results buffer (binding 4) via an
            // appended region, so no extra binding is needed.
            //
            // This uses 7 storage buffers + 1 uniform, staying within the WebGPU
            // minimum of 8 storage buffers per shader stage.
            // --------------------------------------------------------------
            bound_buffers: vec![
                BufferBinding {
                    name: "WorkgroupCollation",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE,
                    buffer: None,
                },
                BufferBinding {
                    name: "ShotState",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                    buffer: None,
                },
                BufferBinding {
                    name: "Ops",
                    is_uniform: false,
                    read_only: true,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                    buffer: None,
                },
                BufferBinding {
                    name: "StateVector",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE,
                    buffer: None,
                },
                BufferBinding {
                    name: "Results",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
                    buffer: None,
                },
                BufferBinding {
                    name: "Diagnostics",
                    is_uniform: false,
                    read_only: false,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
                    buffer: None,
                },
                BufferBinding {
                    name: "Uniforms",
                    is_uniform: true,
                    read_only: false,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    buffer: None,
                },
                // BatchData: noise tables + noise entries + adaptive program
                BufferBinding {
                    name: "BatchData",
                    is_uniform: false,
                    read_only: true,
                    usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                    buffer: None,
                },
            ],
        }
    }
}

impl Drop for GpuResources {
    fn drop(&mut self) {
        // If a device was capturing, stop the capture on drop
        self.stop_graphics_debugger_capture();
    }
}

impl GpuResources {
    pub async fn try_get_adapter() -> std::result::Result<Adapter, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());

        // SPIKE: QDK_GPU_ALLOW_GL=1 also accepts OpenGL adapters (WSL: Mesa's
        // d3d12 Gallium driver over D3D12, with GALLIUM_DRIVER=d3d12).
        let allow_gl = std::env::var_os("QDK_GPU_ALLOW_GL").is_some();
        let backends = if allow_gl {
            wgpu::Backends::PRIMARY | wgpu::Backends::GL
        } else {
            wgpu::Backends::PRIMARY
        };
        let restriction = backend_restriction()?;
        let backends = match &restriction {
            Some((_, only)) => backends & *only,
            None => backends,
        };
        let adapters = instance.enumerate_adapters(backends).await;

        let score_adapter = |adapter: &Adapter| -> (u32, u32, u32, u64) {
            let info = adapter.get_info();
            let (device_score, backend_score) = if is_unsupported_adapter(&info) {
                (0, 0)
            } else {
                (
                    match info.device_type {
                        wgpu::DeviceType::DiscreteGpu => 8,
                        wgpu::DeviceType::IntegratedGpu => 4,
                        wgpu::DeviceType::Other
                            if allow_gl && info.backend == wgpu::Backend::Gl =>
                        {
                            2
                        }
                        _ => 0,
                    },
                    match info.backend {
                        wgpu::Backend::Vulkan | wgpu::Backend::Metal => 2,
                        wgpu::Backend::Dx12 => 1,
                        wgpu::Backend::Gl if allow_gl => 1,
                        _ => 0,
                    },
                )
            };
            let limits = adapter.limits();
            (
                device_score,
                backend_score,
                limits.max_compute_workgroup_storage_size,
                limits.max_storage_buffer_binding_size,
            )
        };

        // Filter to discrete or integrated GPUs that support Vulkan, Metal, or DX12, excluding
        // adapters that are unsupported (scored (0, 0) above).
        // Then sort prefering discrete over integrated, Vulkan/Metal over DX12, and most workgroup memory
        // On Windows we want to prefer Vulkan if possible. It seems to have less issues than DX12.
        // Note that requesting a high-performance adapter via the wgpu API just prefers discrete GPUs also.
        let adapter = adapters
            .into_iter()
            .filter(|a| {
                let score = score_adapter(a);
                // Require a storage buffer of at least 1GB to ensure we can hold large state vectors of up to 27 qubits
                // Note: 1GB is the limit in wgpu currently. See https://github.com/gfx-rs/wgpu/issues/2337#issuecomment-1549935712
                score.0 > 0 /* discrete or integrated */ &&
                score.1 > 0 /* supported backend */ &&
                score.2 >= (1u32 << 14) /* at least 16KB compute workgroup storage (which implies compute capabilities also) */ &&
                score.3 >= if small_bindings_allowed() { 1u64 << 27 } else { 1u64 << 30 } /* at least 1GB storage buffers */
            })
            .max_by_key(score_adapter)
            .ok_or_else(|| match &restriction {
                Some((name, _)) if name == "gl" && !allow_gl => {
                    "No suitable GPU adapter found: QDK_GPU_BACKEND=gl needs QDK_GPU_ALLOW_GL=1"
                        .to_string()
                }
                Some((name, _)) => {
                    format!("No suitable GPU adapter found on QDK_GPU_BACKEND={name}")
                }
                None => "No suitable GPU adapter found".to_string(),
            })?;

        Ok(adapter)
    }

    fn stop_graphics_debugger_capture(&self) {
        if let Some(device) = &self.device
            && self.dbg_capture
        {
            unsafe {
                device.stop_graphics_debugger_capture();
            }
        }
    }

    pub async fn create_device(&mut self, dbg_capture: bool, adaptive: bool) -> Result<(), String> {
        // If we already had a prior device and it was capturing, stop any existing capture on it.
        self.stop_graphics_debugger_capture();

        // Per the WebGPU spec, creating a device multiple times from the same adapter is disallowed,
        // so recreate the adapter as well if creating a device and queue.
        let adapter = Self::try_get_adapter().await?;
        let adapter_limits = adapter.limits();

        // The gpu simulator uses 7 storage buffers in a single bind group, which
        // is within the WebGPU minimum guarantee of 8. The adaptive interpreter
        // stays at 7 by reusing the results buffer for output records rather than
        // adding a dedicated binding.
        let required_storage_buffers = 7;
        if adapter_limits.max_storage_buffers_per_shader_stage < required_storage_buffers {
            return Err(format!(
                "GPU adapter supports only {} storage buffers per shader stage, \
                 but the gpu simulator requires {required_storage_buffers}. \
                 Consider a discrete GPU or the CPU simulator.",
                adapter_limits.max_storage_buffers_per_shader_stage,
            ));
        }

        let required_limits = wgpu::Limits {
            max_storage_buffer_binding_size: (1u64 << 30)
                .min(adapter_limits.max_storage_buffer_binding_size), // 1GB
            ..adapter_limits
        };

        let (device, queue): (Device, Queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("QDK GPU simulator"),
                // Note that mappable primary buffers are a native-only feature, but using here to
                // workaround the Xcode bug described in https://github.com/gfx-rs/wgpu/issues/8111.
                // This will need to be revisited for web support.
                required_features: wgpu::Features::MAPPABLE_PRIMARY_BUFFERS & adapter.features(), // TODO: Can remove this?
                required_limits,
                memory_hints: wgpu::MemoryHints::Performance,
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;

        if dbg_capture {
            unsafe {
                device.start_graphics_debugger_capture();
            }
        }
        // Drop any resources created with a prior device, since the new device will be used now
        self.device_resources = if adaptive {
            GpuDeviceResources::adaptive()
        } else {
            GpuDeviceResources::default()
        };

        // Create the fixed sized buffers
        self.device_resources.bound_buffers[UNIFORM_BUF_IDX].buffer = Some(create_dst_buffer(
            &device,
            std::mem::size_of::<Uniforms>(),
            BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            "Uniform Buffer",
        ));

        self.device_resources.bound_buffers[WORKGROUP_COLLATION_BUF_IDX].buffer =
            Some(create_dst_buffer(
                &device,
                std::mem::size_of::<WorkgroupCollationBuffer>(),
                BufferUsages::STORAGE,
                "Workgroup Collation Buffer",
            ));

        self.adapter = Some(adapter);
        self.device = Some(device);
        self.dbg_capture = dbg_capture;
        self.queue = Some(queue);
        self.create_bind_group_layout()
    }

    pub async fn ensure_device(&mut self, dbg_capture: bool, adaptive: bool) -> Result<(), String> {
        if self.device.is_none() {
            self.create_device(dbg_capture, adaptive).await?;
        }
        Ok(())
    }

    fn create_bind_group_layout(&mut self) -> Result<(), String> {
        let device = self.device.as_ref().ok_or("GPU device not initialized")?;

        #[allow(clippy::cast_possible_truncation)]
        let entries = self
            .device_resources
            .bound_buffers
            .iter()
            .enumerate()
            .map(|(binding, buffer_bindings)| wgpu::BindGroupLayoutEntry {
                binding: binding as u32,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: if buffer_bindings.is_uniform {
                        wgpu::BufferBindingType::Uniform
                    } else {
                        wgpu::BufferBindingType::Storage {
                            read_only: buffer_bindings.read_only,
                        }
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect::<Vec<_>>();

        self.bind_group_layout = Some(device.create_bind_group_layout(
            &wgpu::BindGroupLayoutDescriptor {
                label: Some("Simulator bind group layout"),
                entries: &entries,
            },
        ));
        Ok(())
    }

    /// Creates the compute pipelines from the unified shader source.
    ///
    /// The same `gpu_statevector_shaders.wgsl` source powers both the base (linear op-list) and
    /// adaptive (QIR bytecode interpreter) simulators; `is_adaptive` selects
    /// which code paths are compiled in via the `IS_ADAPTIVE` constant.
    pub(crate) fn create_shaders(
        &mut self,
        params: &RunParams,
        is_adaptive: bool,
    ) -> Result<(), String> {
        let adapter = self.adapter.as_ref().ok_or("GPU adapter not initialized")?;
        let device = self.device.as_ref().ok_or("GPU device not initialized")?;
        let bind_group_layout = self
            .bind_group_layout
            .as_ref()
            .ok_or("Bind group layout not initialized")?; // This is created with the device, so should exist here

        // WGSL forbids zero-length fixed-size arrays, so the adaptive program
        // table sizes are clamped to a minimum of 1. In base mode these tables
        // are unused (the adaptive code paths are compiled out), so the minimal
        // size just keeps the module valid.
        let replacements = [
            ("QUBIT_COUNT", params.qubit_count.to_string()),
            ("RESULT_COUNT", (params.result_count + 1).to_string()), // +1 for result code per shot
            (
                "WORKGROUPS_PER_SHOT",
                params.workgroups_per_shot.to_string(),
            ),
            ("ENTRIES_PER_THREAD", params.entries_per_thread.to_string()),
            ("THREADS_PER_WORKGROUP", THREADS_PER_WORKGROUP.to_string()),
            ("MAX_QUBIT_COUNT", MAX_QUBIT_COUNT.to_string()),
            (
                "MAX_QUBITS_PER_WORKGROUP",
                MAX_QUBITS_PER_WORKGROUP.to_string(),
            ),
            ("NOISE_TABLE_COUNT", params.noise_table_count.to_string()),
            ("NOISE_ENTRY_COUNT", params.noise_entry_count.to_string()),
            ("MAX_REGISTERS", params.num_registers.max(1).to_string()),
            ("MAX_MEMORY", params.max_memory.max(1).to_string()),
            (
                "MAX_PROGRAM_MEMORY",
                (params.num_constant_data + super::shader_types::MAX_ALLOCA_SIZE).to_string(),
            ),
            (
                "MAX_CALL_DEPTH",
                super::shader_types::MAX_CALL_DEPTH.to_string(),
            ),
            (
                "INSTRUCTIONS_SIZE",
                params.num_instructions.max(1).to_string(),
            ),
            ("BLOCK_TABLE_SIZE", params.num_blocks.max(1).to_string()),
            (
                "FUNCTION_TABLE_SIZE",
                params.num_functions.max(1).to_string(),
            ),
            ("PHI_TABLE_SIZE", params.num_phi_entries.max(1).to_string()),
            (
                "SWITCH_CASES_SIZE",
                params.num_switch_cases.max(1).to_string(),
            ),
            ("CALL_ARGS_SIZE", params.num_call_args.max(1).to_string()),
            (
                "CONSTANT_DATA_SIZE",
                params.num_constant_data.max(1).to_string(),
            ),
            ("OUTPUT_RECORD_COUNT", params.num_output_records.to_string()),
            ("IS_ADAPTIVE", is_adaptive.to_string()),
            (
                "TRACE_STOP",
                format!(
                    "{}u",
                    std::env::var("QDK_GPU_TRACE_STOP")
                        .ok()
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(0)
                ),
            ),
        ];

        let mut shader_src =
            stamp_shader_consts(include_str!("gpu_statevector_shaders.wgsl"), &replacements);

        // Strip out DX12-incompatible code sections if needed
        if adapter.get_info().backend == wgpu::Backend::Dx12
            || std::env::var_os("QDK_GPU_STRIP_DX12").is_some()
        {
            shader_src = strip_dx12_sections(&shader_src);
        }
        if let Some(path) = std::env::var_os("QDK_GPU_DUMP_WGSL") {
            let _ = std::fs::write(path, &shader_src);
        }

        let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GPU Simulator Shader Module"),
            source: wgpu::ShaderSource::Wgsl(shader_src.into()),
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("GPU simulator pipeline layout"),
            bind_group_layouts: &[Some(bind_group_layout)],
            immediate_size: 0,
        });

        let get_kernel = |name: &str| -> ComputePipeline {
            device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some(&format!("GPU kernel - {name}")),
                layout: Some(&pipeline_layout),
                module: &shader_module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        self.device_resources.kernels = Some(GpuKernels {
            init_op: get_kernel("initialize"),
            prepare_op: get_kernel("prepare_op"),
            execute_op: get_kernel("execute"),
            interpret_classical: get_kernel("interpret_classical"),
        });

        Ok(())
    }

    pub fn get_kernels(&self) -> Result<&GpuKernels, String> {
        self.device_resources
            .kernels
            .as_ref()
            .ok_or("GPU kernels not initialized".to_string())
    }

    fn ensure_buffer(device: &Device, buf_binding: &mut BufferBinding, min_size: usize) {
        if buf_binding.buffer.is_none() {
            let new_buffer =
                create_dst_buffer(device, min_size, buf_binding.usage, buf_binding.name);
            buf_binding.buffer = Some(new_buffer);
        }
    }

    pub fn get_bind_group(&mut self) -> Result<BindGroup, String> {
        if let Some(ref bind_group) = self.device_resources.bind_group {
            // Already created. BindGroup largely wraps ref-counted handles, so cloning is cheap.
            return Ok(bind_group.clone());
        }

        let device = self.device.as_ref().ok_or("GPU device not initialized")?;
        let bind_group_layout = self.bind_group_layout.as_ref().ok_or("Missing layout")?;
        let bound_buffers = &mut self.device_resources.bound_buffers;

        // Even if correlated noise is not used, the batch data buffer needs to exist to be bound
        Self::ensure_buffer(device, &mut bound_buffers[BATCH_DATA_BUF_IDX], 16);

        // Ensure all buffers are created
        if bound_buffers.iter().any(|entry| entry.buffer.is_none()) {
            return Err(
                "All buffers to bind must be created before creating the bind group".to_string(),
            );
        }

        #[allow(clippy::cast_possible_truncation)]
        let entries: Vec<BindGroupEntry> = bound_buffers
            .iter()
            .enumerate()
            .map(|(idx, buffer_bindings)| BindGroupEntry {
                binding: idx as u32,
                resource: buffer_bindings
                    .buffer
                    .as_ref()
                    .expect("Buffer should exist")
                    .as_entire_binding(),
            })
            .collect();

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Simulator Bind Group"),
            layout: bind_group_layout,
            entries: &entries,
        });
        self.device_resources.bind_group = Some(bind_group.clone());
        Ok(bind_group)
    }

    pub fn upload_uniform(&self, uniforms: &Uniforms) -> Result<(), String> {
        let queue = self.queue.as_ref().ok_or("GPU queue not initialized")?;
        let uniform_buffer = &self.try_get_buffer(UNIFORM_BUF_IDX)?;
        queue.write_buffer(uniform_buffer, 0, bytes_of(uniforms));
        Ok(())
    }

    pub fn get_encoder(&self, label: &str) -> Result<CommandEncoder, String> {
        let device = self.device.as_ref().ok_or("GPU device not initialized")?;
        Ok(device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) }))
    }

    pub fn submit_command_buffer(&self, buffer: CommandBuffer) -> Result<(), String> {
        let queue = self.queue.as_ref().ok_or("GPU queue not initialized")?;
        queue.submit([buffer]);
        Ok(())
    }

    pub fn upload_ops_data(&mut self, ops: &[u8]) -> Result<(), String> {
        self.upload_data(ops, OPS_BUF_IDX)
    }

    /// Clear the `BatchData` buffer (used by both base and adaptive modes).
    pub fn free_batch_data_buffer(&mut self) {
        self.device_resources.bound_buffers[BATCH_DATA_BUF_IDX].buffer = None;
        self.device_resources.bind_group = None;
    }

    fn try_get_buffer(&self, buf_idx: usize) -> Result<&Buffer, String> {
        self.device_resources.bound_buffers[buf_idx]
            .buffer
            .as_ref()
            .ok_or_else(|| format!("Buffer at index {buf_idx} not initialized"))
    }

    // Verify that the per-run buffers are created and of sufficient size, recreating them if needed
    pub fn ensure_run_buffers(
        &mut self,
        shot_state_buffer_size: usize,
        state_vector_buffer_size: usize,
        results_buffer_size: usize,
        diagnostics_buffer_size: usize,
    ) -> Result<(), String> {
        let device = self.device.as_ref().ok_or("GPU device not initialized")?;

        let mut check_buffer = |idx: usize, required_size: usize| {
            let buf_binding = &mut self.device_resources.bound_buffers[idx];
            if let Some(ref buffer) = buf_binding.buffer
                && buffer.size() == required_size as u64
            {
                // Buffer is already the correct size, no need to recreate
            } else {
                let new_buffer =
                    create_dst_buffer(device, required_size, buf_binding.usage, buf_binding.name);
                buf_binding.buffer = Some(new_buffer);
                self.device_resources.bind_group = None; // Invalidate bind group to recreate later
            }
        };

        for (idx, size) in [
            (SHOT_STATE_BUF_IDX, shot_state_buffer_size),
            (STATE_VECTOR_BUF_IDX, state_vector_buffer_size),
            (RESULTS_BUF_IDX, results_buffer_size),
            (DIAGNOSTICS_BUF_IDX, diagnostics_buffer_size),
        ] {
            check_buffer(idx, size);
        }
        Ok(())
    }

    fn upload_data(&mut self, data: &[u8], buf_idx: usize) -> Result<(), String> {
        let device = self.device.as_ref().ok_or("GPU device not initialized")?;
        let queue = self.queue.as_ref().ok_or("GPU queue not initialized")?;

        // Skip uploading empty data, the placeholder buffers from bind group creation suffice
        if data.is_empty() {
            return Ok(());
        }

        let dst_buffer = &mut self.device_resources.bound_buffers[buf_idx];

        if let Some(ref buffer) = dst_buffer.buffer
            && buffer.size() == data.len() as u64
        {
            // Buffer is already the correct size, no need to recreate
            copy_data_to_gpu(device, queue, data, buffer)?;
        } else {
            let new_buffer =
                create_dst_buffer(device, data.len(), dst_buffer.usage, dst_buffer.name);
            copy_data_to_gpu(device, queue, data, &new_buffer)?;
            dst_buffer.buffer = Some(new_buffer);
            self.device_resources.bind_group = None; // Invalidate bind group to recreate later
        }
        Ok(())
    }

    pub async fn download_batch_results(&self) -> Result<(Vec<u32>, Box<DiagnosticsData>), String> {
        let device = self.device.as_ref().ok_or("GPU device not initialized")?;
        let results = self.try_get_buffer(RESULTS_BUF_IDX)?;
        let diagnostics = self.try_get_buffer(DIAGNOSTICS_BUF_IDX)?;

        let download = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Download buffer"),
            size: results.size() + diagnostics.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self.get_encoder("Download Command Encoder")?;

        // Copy the results and diagnostics to the download buffer
        encoder.copy_buffer_to_buffer(results, 0, &download, 0, results.size());
        encoder.copy_buffer_to_buffer(
            diagnostics,
            0,
            &download,
            results.size(),
            diagnostics.size(),
        );

        let command_buffer = encoder.finish();
        self.submit_command_buffer(command_buffer)?;

        // Now map and convert the data
        // Fetching the actual results is a real pain. For details, see:
        // https://github.com/gfx-rs/wgpu/blob/v26/examples/features/src/repeated_compute/mod.rs#L74

        // Cross-platform readback: async map + native poll
        let buffer_slice = download.slice(..);

        let (sender, receiver) = futures::channel::oneshot::channel();

        buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
            if let Err(ref e) = result {
                // NOTE: Should we just panic here? Or maybe let the receiver handle it?
                eprintln!("Buffer mapping failed: {e:?}");
            }
            let _ = sender.send(result);
        });

        // Block until all pending GPU work is complete
        device
            .poll(PollType::wait_indefinitely())
            .expect("GPU poll failed");

        // Await the mapping completion (which is a Result of a Result - check both)
        let map_result = receiver.await.expect("Failed to receive map completion");
        map_result.expect("Buffer mapping failed");

        // Read, copy out, and unmap.
        let data = buffer_slice.get_mapped_range();

        // Fetch results and diagnostics from the download buffer to return
        #[allow(clippy::cast_possible_truncation)]
        let results_bytes = results.size() as usize;
        let results_data = &data[..results_bytes];

        let diagnositcs_data = &data[results_bytes..];
        // In adaptive mode, the GPU diagnostics buffer may be larger than the Rust struct
        // (due to ShotData including InterpreterState + registers on the GPU side).
        // Only read the bytes that map to the Rust DiagnosticsData layout.
        let diag_rust_size = std::mem::size_of::<DiagnosticsData>();
        // Keep this on the heap to avoid large stack frames in debug builds.
        let diagnostics = Box::new(*from_bytes::<DiagnosticsData>(
            &diagnositcs_data[..diag_rust_size],
        ));
        let batch_results: Vec<u32> = cast_slice(results_data).to_vec();

        drop(data);
        download.unmap();

        Ok((batch_results, diagnostics))
    }
}

// Adaptive Profile implementations.
impl GpuResources {
    #[must_use]
    pub fn adaptive() -> Self {
        Self {
            adapter: None,
            device: None,
            bind_group_layout: None,
            dbg_capture: false,
            queue: None,
            device_resources: GpuDeviceResources::adaptive(),
        }
    }

    pub fn get_bind_group_adaptive(&mut self) -> Result<BindGroup, String> {
        if let Some(ref bind_group) = self.device_resources.bind_group {
            // Already created. BindGroup largely wraps ref-counted handles, so cloning is cheap.
            return Ok(bind_group.clone());
        }

        let device = self.device.as_ref().ok_or("GPU device not initialized")?;
        let bind_group_layout = self.bind_group_layout.as_ref().ok_or("Missing layout")?;
        let bound_buffers = &mut self.device_resources.bound_buffers;

        // Even if correlated noise is not used, the batch data buffer needs to exist to be bound
        Self::ensure_buffer(device, &mut bound_buffers[BATCH_DATA_BUF_IDX], 16);

        // Ensure all buffers are created
        if bound_buffers.iter().any(|entry| entry.buffer.is_none()) {
            return Err(
                "All buffers to bind must be created before creating the bind group".to_string(),
            );
        }

        #[allow(clippy::cast_possible_truncation)]
        let entries: Vec<BindGroupEntry> = bound_buffers
            .iter()
            .enumerate()
            .map(|(idx, buffer_bindings)| BindGroupEntry {
                binding: idx as u32,
                resource: buffer_bindings
                    .buffer
                    .as_ref()
                    .expect("Buffer should exist")
                    .as_entire_binding(),
            })
            .collect();

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Simulator Bind Group"),
            layout: bind_group_layout,
            entries: &entries,
        });
        self.device_resources.bind_group = Some(bind_group.clone());
        Ok(bind_group)
    }

    // --- Adaptive interpreter buffer uploads ---

    /// Upload the combined batch data (noise tables + noise entries + program) to binding 7.
    pub fn upload_batch_data(&mut self, data: &[u8]) -> Result<(), String> {
        self.upload_data(data, BATCH_DATA_BUF_IDX)
    }

    /// Write interpreter state + registers into the shots buffer at the correct offset.
    /// The data is a contiguous block of per-shot interpreter state + register data that
    /// starts at `shot_base_offset` bytes from the beginning of the shots buffer.
    pub fn upload_interpreter_data_to_shots(
        &self,
        data: &[u8],
        shot_base_offset: usize,
    ) -> Result<(), String> {
        let queue = self.queue.as_ref().ok_or("GPU queue not initialized")?;
        let buf = self.try_get_buffer(SHOT_STATE_BUF_IDX)?;
        queue.write_buffer(buf, shot_base_offset as u64, data);
        Ok(())
    }

    /// Zero the diagnostics header (`error_code` + `termination_count`) before each batch.
    pub fn reset_diagnostics_header(&self) -> Result<(), String> {
        let queue = self.queue.as_ref().ok_or("GPU queue not initialized")?;
        let buf = self.try_get_buffer(DIAGNOSTICS_BUF_IDX)?;
        queue.write_buffer(buf, 0, &[0u8; 8]); // error_code (4 bytes) + termination_count (4 bytes)
        Ok(())
    }

    /// Read back the termination count from the diagnostics buffer (offset 4, size 4).
    pub async fn download_termination_count(&self) -> Result<u32, String> {
        let device = self.device.as_ref().ok_or("GPU device not initialized")?;
        let diag_buf = self.try_get_buffer(DIAGNOSTICS_BUF_IDX)?;

        let download = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Termination Count Download"),
            size: 4,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self.get_encoder("Termination Count Copy Encoder")?;
        // termination_count is at byte offset 4 in DiagnosticsData (after error_code)
        encoder.copy_buffer_to_buffer(diag_buf, 4, &download, 0, 4);
        self.submit_command_buffer(encoder.finish())?;

        let buffer_slice = download.slice(..);
        let (sender, receiver) = futures::channel::oneshot::channel();
        buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        device
            .poll(PollType::wait_indefinitely())
            .expect("GPU poll failed");
        receiver
            .await
            .expect("Failed to receive map completion")
            .expect("Buffer mapping failed");

        let data = buffer_slice.get_mapped_range();
        let value = *from_bytes::<u32>(&data);
        drop(data);
        download.unmap();
        Ok(value)
    }
}

/// Stamps compile-time constant values into the shader source.
///
/// `gpu_statevector_shaders.wgsl` declares its host-substituted constants with a literal
/// default followed by a `// REPLACE` marker, e.g.
/// `const QUBIT_COUNT: i32 = 8; // REPLACE`. Keeping a valid literal default
/// (rather than a `{{PLACEHOLDER}}` token) lets editor tooling parse the file.
/// This walks the source line by line and, for every `// REPLACE` line, swaps
/// the literal default for the value provided in `replacements`, keyed by the
/// constant's name. Every `// REPLACE` constant must have a matching entry.
fn stamp_shader_consts(source: &str, replacements: &[(&str, String)]) -> String {
    let mut result = String::with_capacity(source.len());

    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("const ") && line.trim_end().ends_with("// REPLACE") {
            // Extract the constant name: between "const " and ':'.
            let after_const = &trimmed["const ".len()..];
            let name = after_const
                .split(':')
                .next()
                .map(str::trim)
                .expect("REPLACE const line must declare a name");
            let value = &replacements
                .iter()
                .find(|(n, _)| *n == name)
                .unwrap_or_else(|| panic!("no replacement value provided for const `{name}`"))
                .1;

            // Rebuild the line as: "<up to '='>= <value>; // REPLACE",
            // preserving the original indentation and trailing marker.
            let eq = line.find('=').expect("REPLACE const line must contain '='");
            result.push_str(&line[..eq]);
            result.push_str("= ");
            result.push_str(value);
            result.push_str("; // REPLACE");
        } else {
            result.push_str(line);
        }
        result.push('\n');
    }

    result
}

/// Strips out sections of code delimited by DX12-start-strip and DX12-end-strip comments
fn strip_dx12_sections(source: &str) -> String {
    let mut result = String::new();
    let mut in_strip_section = false;

    for line in source.lines() {
        if line.trim() == "// DX12-start-strip" {
            in_strip_section = true;
            continue;
        }
        if line.trim() == "// DX12-end-strip" {
            in_strip_section = false;
            continue;
        }
        if !in_strip_section {
            result.push_str(line);
            result.push('\n');
        }
    }

    result
}

fn create_dst_buffer(
    device: &Device,
    buffer_size: usize,
    usage: BufferUsages,
    label: &str,
) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size: buffer_size as u64,
        usage,
        mapped_at_creation: false,
    })
}

fn copy_data_to_gpu(
    device: &Device,
    queue: &Queue,
    data: &[u8],
    target: &Buffer,
) -> Result<(), String> {
    let upload_buffer = device.create_buffer(&BufferDescriptor {
        label: Some("Tmp Upload Buffer"),
        size: data.len() as u64,
        usage: BufferUsages::COPY_SRC | BufferUsages::MAP_WRITE,
        mapped_at_creation: true,
    });

    upload_buffer
        .slice(..)
        .get_mapped_range_mut()
        .copy_from_slice(data);
    upload_buffer.unmap();

    // Copy from the upload buffer to the GPU buffer
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("Buffer Upload Copy Encoder"),
    });
    encoder.copy_buffer_to_buffer(&upload_buffer, 0, target, 0, data.len() as u64);
    queue.submit([encoder.finish()]);

    Ok(())
}
