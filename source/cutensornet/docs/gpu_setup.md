# The GPU setup check: its terms and steps

The details behind the README's
[GPU setup check](../README.md#the-gpu-setup-check): the check's terms,
each step it takes, how and why, and the rule its driver advice follows.

## The check's terms

The steps use these terms, which a user new to CUDA or to the crate meets
first here:

- **CUDA device:** as [the algebra's terms](engine.md#the-algebras-terms)
  define it. The **engine's device** is the one the algebra runs on.
- **Compute capability:** NVIDIA's version of a GPU's architecture,
  major.minor, such as 8.0 for an A100. It says which GPUs a library
  supports.
- **Setup guide:** what a library's module declares for the check
  ([`LibrarySetupGuide`](../src/libraries/setup_guide.rs)): what the check
  shows of the library and advises and, where the library has them, what
  it needs of the host, what to do when a CUDA call about the driver
  fails, and the lowest compute capability the library runs on.
- **Trial run:** the smallest GPU run of the engine, made by the check.

## The steps

Once discovery succeeds, the check reads the devices and makes the trial
run, whatever the host shows. The order below is the advice's priority:
it advises the first problem met.

| Step                                                                                             | How                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Why                                                                                                                                                                                                                                                                                                                               |
| ------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **The libraries** ([`discovery.rs`](../src/discovery.rs), [`libraries.rs`](../src/libraries.rs)) | `discover_with`, given the caller's `PackagedLibraries`. [`gpu_setup/advice.rs`](../src/gpu_setup/advice.rs) advises the first fault, an invalid override first. A copy at fault is to be replaced by the exact build discovery accepts, installed or named by its override; when its override named that copy, the override is to be pointed at that build, or unset. An invalid override is to be set to the absolute path of a library file, or unset. An install is advised with the packager's command, when given, and a restart of the process. A failed call that reads a version is quoted as recorded, then advised: for the driver's version, by [the driver rule](#the-driver-rule), citing NVIDIA's CUDA Toolkit release notes for a 12.9 driver; for another version, by the copy's remedy | the check loads what a GPU run would load. An install displaces neither an override nor a copy already loaded in the process. The paths tried, the loader's messages and CUDA's statuses are facts; a cause guessed from them can be wrong                                                                                        |
| **The host** ([`libraries/cuda_runtime.rs`](../src/libraries/cuda_runtime.rs))                   | each library's setup guide reads its report for a problem of the host. Today only the CUDA Runtime's does: no NVIDIA driver, or one older than CUDA 12's floor ([`DRIVER_FLOOR`](../src/libraries/cuda_runtime.rs))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | what a library needs of the host is the library's to say, so a library bound later brings its own check                                                                                                                                                                                                                           |
| **The devices** ([`gpu_setup/device_report.rs`](../src/gpu_setup/device_report.rs))              | how many CUDA devices the process sees, and the compute capability and memory of the engine's device, read through the loaded CUDA Runtime. It is a problem when they cannot be read, when there is no device, or when the engine's device is below the highest compute capability the setup guides require, today cuTensorNet's ([`libraries/cutensornet.rs`](../src/libraries/cutensornet.rs)). When CUDA cannot count the devices with status 3, 34 or 35 (`UnusableDriver`), the error is quoted, then advised by [the driver rule](#the-driver-rule); another failed call is quoted with CUDA's status and message, with a check of the GPUs that names no device, since CUDA's ordinal need not be the GPU listing's                                                                               | each library says which devices it supports, so a library bound later brings its own floor. The memory free as a run goes, which other processes share, bounds the max bond dimension it can reach; the check shows it as read. No other device is read, since reading one keeps a CUDA context on it for the life of the process |
| **The trial run** ([`gpu_setup.rs`](../src/gpu_setup.rs))                                        | a `CudaMpsEngine` on the engine's device prepares two qubits, and applies a Hadamard to the first and a CNOT from it to the second. The second's probability of One must be 1/2 within [`TRIAL_RUN_TOLERANCE`](../src/gpu_setup.rs). A failure is shown with its causes. For a wrong value, the advice states the value read and the exact one, then a reinstall to try again on fresh copies; an override that named a copy loaded is to be pointed at the new copy, or unset                                                                                                                                                                                                                                                                                                                           | the smallest run that makes cuTensorNet compute on the device, and checks what it computes. The engine applies a one-qubit gate and reads a probability on the host, so the CNOT's gate split is what runs there. A device the engine cannot use, or a wrong value read, is found here                                            |

## The driver rule

The advice for a failed CUDA call about the driver names a driver version
only on evidence: the driver version read and CUDA's status
([`cuda_runtime.rs`](../src/libraries/cuda_runtime.rs)).

- A read below CUDA 12's floor, 0 (no driver) included, gets that floor.
- Otherwise, status 35 (`cudaErrorInsufficientDriver`) gets a driver for
  CUDA 12.9, unless the read is already at 12.9 or above.
- Any other case gets a check of the driver's installation.
