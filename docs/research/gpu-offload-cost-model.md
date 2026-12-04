# A profitability model for automatic CPU/GPU placement (input to 8.Lab, 8.3d, 8.S4b)

Written 2026-12-03 for the owner's question: "after a short stress test of the target machine, can a mathematical model decide whether a function, loop or chain of operations runs on the CPU (scalar, SIMD, several cores) or on a GPU, for many kinds of machines?" It builds on [gpu-placement-lessons.md](gpu-placement-lessons.md) (our first measurement and the owner's stress-test proposal), [D-49](../roadmap/oxiscript.md#d-49) (executors `standard` and `gpu`, `@place`, `@expect`, the order "control first, then a size threshold, then measured `auto`"), [D-53](../roadmap/oxiscript.md#d-53) (the Koval Hardware Profile is the one machine description), [oxiscript-executor-model-spec.md](oxiscript-executor-model-spec.md) (executor rules, accuracy classes) and [oxiscript-simd-gpu-design.md](oxiscript-simd-gpu-design.md) section 4.6 (`Resident<T>`, visible transfers).

**Evidence tags** (as in [oxiscript-optimization-survey.md](oxiscript-optimization-survey.md)). `[R]` repository fact or our own measurement; `[S]` bibliographic record **and** abstract (or an equivalent publisher/author summary) checked for this note; `[S: record]` only the bibliographic record (Crossref) was checked, the content claim comes from a secondary source named in the row; `[S: full text read]` an author copy of the paper was read for the parts used here; `[V]` verified earlier in this repository and reused (the row says where); `[U]` not verified here, from memory, check before quoting; `[P]` our proposal or estimate. No literature error figure is used as our expected error.

---

## 0. Summary

1. **The model is a roofline per executor plus explicit transfer terms, evaluated over a chain.** For each region (function, `parallel for`, combinator call) the compiler knows how many operations of each class it does and how many bytes it touches and must move; the hardware profile says how fast each executor does each class, how fast each memory and each link is, and what each fixed cost (launch, pipeline compile, fork/join, map) is. Time on an executor = fixed costs + the slower of "compute" and "memory" (the roofline of Williams, Waterman and Patterson) + transfers (an alpha-beta, LogGP-style link model). A chain of regions is placed by a shortest path over residency states (host or device), so transfers are paid only at the ends of a resident chain. [P]
2. **The decision is a build-time constant per machine profile, not a run-time guess.** Because times are close to affine in the problem size `n`, the comparison reduces to one break-even size `n*` per region (D-49 step 2: "one comparison before the call"), computed from the profile and the region's counts, with a safety margin `m` (default 0.5, the owner's "clear advantage, e.g. over 1.5x") applied to a pessimistic estimate; hysteresis lives in the tool that writes the profile, not in the compiler. The same source and the same profile hash give the same placement. [P]
3. **Automatic switching is allowed only where it cannot change results**: between executors of the same accuracy class (class E: integers, the blur) or where a law or `@approx` gives permission for floats; `@place` and `@expect` keep their D-49 meaning; a GPU-less machine simply has no `gpu` term. [P, from the executor spec and D-49]
4. **Our own two data points already falsify the simplest transfer model.** On the R7 260X, upload runs at 3.9 GiB/s for 4 MiB but 2.9 GiB/s for 64 MiB, and readback at 2.4 GiB/s versus 1.0 GiB/s; a straight-line fit gives negative fixed costs. Transfer cost must be measured at several sizes and on the exact API path the runtime uses (StarPU's history-based models do the same). [R]
5. **What decides the blur is the CPU baseline and readback, not the GPU kernel.** With the measured numbers and margin 0.5, a one-off 4096x4096 blur goes to the GPU only if the optimised CPU is less than 1.46x faster than the naive one; a chain of resident blurs pays off after 4 operations if SIMD makes the CPU 4x faster, after 9 if 8x, after 58 if 16x. These are testable predictions for the measurements now running. [R arithmetic, P predictions]
6. **The stress test needs about 3-6 s per device** (section 3): transfer cost at four sizes in both directions on the real path, launch and pipeline-compile cost, device-memory bandwidth, throughput per operation class on both executors, all-core CPU bandwidth and fork/join cost, and on unified memory the map cost and bandwidth contention. Most fit as additive members of the Koval Hardware Profile's proposed stage 5b; section 3.3 lists the members to add.
7. **Run-time measurements correct the model offline**, never inside the compiler: the placement report (8.S4b) records predicted and measured times; a separate step fits per-region correction factors with shrinkage and writes a correction file that is hashed into the build like the profile. Exploration (trying the other executor) happens only in an explicit calibration mode. [P]

---

## 1. Surveyed models

Each entry: what it is, what it needs as input, known error and limits, and how well it carries over to other machines. "Transfers across architectures" means: would the same equations hold on a discrete PCIe GPU, an integrated/unified-memory GPU, WebGPU in a browser, and a machine with no accelerator.

### 1.1 Bound models: roofline and its family

**Roofline** (Williams, Waterman, Patterson, "Roofline: an insightful visual performance model for multicore architectures", CACM 52(4), 2009, [doi:10.1145/1498765.1498785](https://doi.org/10.1145/1498765.1498785)) [S: record; content widely restated, U for exact wording]. Attainable performance = min(peak compute, arithmetic intensity x peak memory bandwidth), where *arithmetic intensity* is operations per byte moved to or from memory. Input: peak compute and bandwidth (measured or datasheet), and the kernel's operations and bytes. Error: it is an upper bound, not a prediction; real kernels sit below it by latency, imbalance and launch overhead. Transfers: perfectly; it is the shape every model below uses. Limit for us: it has no term for the host-device link or fixed costs, which dominate our measurement.

**Cache-aware roofline** (Ilic, Pratas, Sousa, "Cache-aware Roofline model: Upgrading the loft", IEEE CAL 13(1), 2014, [doi:10.1109/L-CA.2013.6](https://doi.org/10.1109/L-CA.2013.6)) [S: record; content from the authors' later summaries and the ERCIM note]. Counts bytes as seen from the core and gives one bandwidth ceiling per memory level (L1, L2, L3, DRAM); adopted in Intel Advisor. Input: per-level bandwidths (microbenchmarks) and the working set. Use for us: pick the CPU bandwidth term by working-set size (the KHP latency members already measure four working-set sizes).

**Hierarchical roofline for GPUs** (Yang, Kurth, Williams, CCPE 2020, [doi:10.1002/cpe.5547](https://doi.org/10.1002/cpe.5547)) [S: record; search summaries say it puts L1, L2, device memory and system memory ceilings in one chart]. Shows the same idea on a GPU; whether its "system memory" ceiling is the PCIe link was not confirmed.

**Energy roofline** (Choi, Bedard, Fowler, Vuduc, "A Roofline Model of Energy", IPDPS 2013, [doi:10.1109/IPDPS.2013.77](https://doi.org/10.1109/IPDPS.2013.77)) [S]. Describes a machine by time **and energy** per operation and per word moved; since time overlaps but energy adds, the energy bound is a smooth "arch line" rather than a sharp roof, and a time-energy trade-off appears under stated conditions. Use for us: an optional second objective (battery devices, phones) with the same inputs plus two energy constants per executor; not in the first model.

**Gables** (Hill, Janapa Reddi, "Gables: A Roofline Model for Mobile SoCs", HPCA 2019, [doi:10.1109/HPCA.2019.00047](https://doi.org/10.1109/HPCA.2019.00047)) [S]. Retargets roofline to a system on chip: one roofline per accelerator (CPU cluster, GPU, DSP, NPU), work divided among them, a shared memory bandwidth bound for the whole chip. Input: per-block peak and bandwidth, the work fractions. This is the closest published shape to what we need for integrated GPUs, Raspberry Pi and future NPUs: **one executor table, shared DRAM**. Limit: an upper bound for early design, not a validated predictor of a given program.

**"Debunking the 100X GPU vs. CPU myth"** (Lee et al., ISCA 2010, [doi:10.1145/1815961.1816021](https://doi.org/10.1145/1815961.1816021)) [S: full text read]. After tuning both sides, a GTX 280 was on average 2.5x a Core i7 960 on a set of throughput kernels (14 of them [U]), transfers excluded by assumption ("the GPU results as presented here are an upper bound"). The point for the model: the CPU term must describe the **optimised** CPU (SIMD, all cores), or the model sends work to the GPU that the CPU would do faster (lesson 5 in [gpu-placement-lessons.md](gpu-placement-lessons.md)).

### 1.2 Where the data is: transfer models

**Gregg and Hazelwood, "Where is the data? Why you cannot debate CPU vs. GPU performance without the answer"** (ISPASS 2011, [doi:10.1109/ISPASS.2011.5762730](https://doi.org/10.1109/ISPASS.2011.5762730)) [S: full text read]. Across a range of kernels and GPUs, including transfers made runs take 2 to 50x longer than the kernel alone. They classify kernels into five categories by their dependence on transfer: Non-Dependent (ND: no transfer, or a seed or one result value), Dependent-Streaming (DS: transfer hidden by asynchronous streaming), Single-Dependent Host-to-Device (SDH2D), Single-Dependent Device-to-Host (SDD2H), Dual-Dependent (DD); a kernel moves between categories with its use (inside a chain of kernels, all but the first and the last are ND). This is exactly the residency question: **the category is a property of the chain, not of the kernel**. Input: measured transfer and kernel times. Transfers across architectures: the categories hold everywhere; on unified memory the DD/SDH2D costs shrink but (section 2.5) do not vanish.

**Boyer, Meng, Kumaran, "Improving GPU Performance Prediction with Data Transfer Modeling"** (IPDPSW/AsHES 2013, [doi:10.1109/IPDPSW.2013.236](https://doi.org/10.1109/IPDPSW.2013.236)) [S]. Extends a kernel-time model with a data-usage analyser over a **sequence of kernels** (which data must actually cross) and a PCIe bus model; transfer time predicted with about 8% average error, and the error of the predicted GPU speedup falls from 255% to 9% once transfers are included. Input: the kernel sequence and its data use (static), bus parameters (measured). The lesson that carries over: a kernel-only model is useless for the placement decision, a cheap transfer model fixes most of it.

**van Werkhoven, Maassen, Seinstra, Bal, "Performance Models for CPU-GPU Data Transfers"** (CCGrid 2014, [doi:10.1109/CCGrid.2014.16](https://doi.org/10.1109/CCGrid.2014.16)) [S: record; abstract seen on a mirror: an analytical model of PCIe transfer time and of overlap of transfers with computation]. According to citing papers (secondhand, not checked) it builds on LogGP and reduces to it for a single stream, and it does not capture partial overlap of two transfer commands. Input: link latency and bandwidth, the overlap strategy (explicit copies, streams, mapped host memory). Relevance: the overlap term of our model (section 2.3) and the "mapped host memory" path for integrated GPUs.

**LogP and LogGP** (Culler et al., "LogP: towards a realistic model of parallel computation", PPoPP 1993, [doi:10.1145/155332.155333](https://doi.org/10.1145/155332.155333) [S: record]; Alexandrov et al., "LogGP: incorporating long messages into the LogP model", SPAA 1995, [doi:10.1145/215399.215427](https://doi.org/10.1145/215399.215427) [S: record]). A message costs latency `L`, sender and receiver overhead `o`, a gap `g` between messages, and for long messages a per-byte gap `G`; a `k`-byte transfer costs about `o + (k-1)G + L + o` [U for exact form]. For a host-device link this collapses to the **alpha-beta model** `t(B) = alpha + B / beta` (alpha = fixed cost, beta = bandwidth), plus `g` when many small transfers are issued back to back. Our measurement shows that one alpha and one beta do not fit even two sizes (section 4.1), so the model uses a measured curve `t_up(B)`, `t_down(B)` and the alpha-beta form only to interpolate between measured points.

**Volkov and Demmel, "Benchmarking GPUs to tune dense linear algebra"** (SC 2008, [doi:10.1109/SC.2008.5214359](https://doi.org/10.1109/SC.2008.5214359)) [S]. Microbenchmarks of the memory system, kernel launch overhead ("prohibits efficient fine-grain computations") and transfers, used to tune dense linear algebra (LU, QR, Cholesky; that the factorisations split work between CPU and GPU is [U]). It is the methodological ancestor of the stress test: measure the few constants that matter, then design around them. (The author copy could not be downloaded; the exact transfer figures were not read.)

**Jablin et al., "Automatic CPU-GPU communication management and optimization" (CGCM)** (PLDI 2011, [doi:10.1145/1993498.1993516](https://doi.org/10.1145/1993498.1993516)) [S: full text read for the introduction and design]. A run-time library plus compiler passes that manage transfers automatically; "cyclic communication patterns are frequently orders of magnitude slower than acyclic patterns", and *map promotion* hoists transfers out of loops so data stays on the GPU (with *alloca promotion* and *glue kernels* to make that possible); 5.36x geomean whole-program speedup over the best sequential CPU on 24 programs. This is the compiler-side version of our residency rule: the decision unit is the chain, and the transfer belongs at the chain's ends. Difference: CGCM inserts transfers automatically, which P-4 forbids for us (transfers are visible); our analogue is choosing between visible paths.

### 1.3 Analytical GPU kernel models

**Hong and Kim, "An analytical model for a GPU architecture with memory-level and thread-level parallelism awareness"** (ISCA 2009, [doi:10.1145/1555754.1555775](https://doi.org/10.1145/1555754.1555775)) [S: full text read (technical-report version)]. Kernel time from two quantities: MWP (memory warp parallelism, how many memory requests can be in flight) and CWP (computation warp parallelism, how much computation other warps do while one waits). Inputs (its Table 1): 21 parameters, among them clock, DRAM bandwidth, DRAM latency, departure delays for coalesced and uncoalesced accesses (measured per GPU), threads per block and blocks (from the program), and per-thread counts of computation, memory, coalesced, uncoalesced and synchronisation instructions (from source analysis). Error: geometric mean absolute error 5.4% on microbenchmarks and 13.3% on GPU applications. Transfers across architectures: poorly; the parameters are tied to NVIDIA warps and coalescing rules of 2009, and every new architecture needs new departure delays. Lesson for us: a kernel model at this depth is not worth it for a placement decision; the roofline plus a measured efficiency factor per operation class is enough when transfers and fixed costs dominate, and the efficiency factor is learned from measurement (section 2.7). Later models of this family (e.g. GPUMech, MICRO 2014 [U]) and surveys of GPU performance models [U] report the same pattern: good accuracy for the modelled architecture, poor portability.

### 1.4 Heterogeneous partitioning and adaptive mapping

**Qilin** (Luk, Hong, Kim, "Qilin: exploiting parallelism on heterogeneous multiprocessors with adaptive mapping", MICRO 2009, [doi:10.1145/1669112.1669121](https://doi.org/10.1145/1669112.1669121)) [S: full text read for the model section]. A *training run* executes a kernel on CPU and GPU at several sizes; curve fitting gives two **linear** projections `T_C(N) = a_c + b_c N` and `T_G(N) = a_g + b_g N`, stored in a database per program and machine. For a new size `N_r`, the fraction `beta` of work on the CPU minimises `max(p/(p-1) T_C(beta N_r), T_G((1-beta) N_r))` (the factor `p/(p-1)` because one of `p` CPU cores drives the GPU); the three cases are "all GPU", "all CPU", or a split at the crossing point. A new hardware configuration triggers a new training run. Results: within 94% of the best manual mapping found by exhaustive search; 25% less time and 20% less energy than static mappings on average. Transfers across architectures: well, because it measures instead of modelling, but it needs a training run per program and machine. Two things we take: the affine form `a + bN` (it yields one break-even size), and the "core that feeds the GPU" correction. One thing we do not take by default: splitting one region across both executors (it doubles the result-merging code and makes the placement report harder; an open question in section 5).

**StarPU** (Augonnet, Thibault, Namyst, Wacrenier, "StarPU: a unified platform for task scheduling on heterogeneous multicore architectures", CCPE 2011, [doi:10.1002/cpe.1631](https://doi.org/10.1002/cpe.1631) [S: record]; Augonnet, Thibault, Namyst, "Automatic Calibration of Performance Models on Heterogeneous Multicore Architectures", Euro-Par 2009 workshops, [doi:10.1007/978-3-642-14122-5_9](https://doi.org/10.1007/978-3-642-14122-5_9) [S]). A task runtime that places each task with performance models learned during runs: history tables keyed by a hash of the task's data sizes, built dynamically "without requiring programmer-supplied models", plus regression models `alpha * size^beta` and `a * size^b + c` that become valid only after enough measurements (from the `starpu_perfmodel.h` header, [S]). Its schedulers (e.g. "dmda", deque model data aware [U]) add the predicted transfer time to the predicted task time, in the spirit of HEFT (Topcuoglu, Hariri, Wu, "Performance-effective and low-complexity task scheduling for heterogeneous computing", IEEE TPDS 2002, [doi:10.1109/71.993206](https://doi.org/10.1109/71.993206) [S: record]). Transfers across architectures: very well, since everything is measured; cost: models are per kernel and need calibration runs. What we take: **history per (region, size bucket)** as the correction layer, validity only after `k` samples.

**Stone, "Multiprocessor scheduling with the aid of network flow algorithms"** (IEEE TSE 1977, [doi:10.1109/TSE.1977.233840](https://doi.org/10.1109/TSE.1977.233840)) [S: record; content U]. The classical result that assigning modules to **two** processors to minimise the sum of execution and communication costs is a minimum cut in a flow graph, hence solvable exactly in polynomial time. This is our case (two executors, sum of times when the host waits for the GPU): a chain is a shortest path, a general data-flow graph of regions is a min-cut. [U for the exact theorem statement; the min-cut formulation for two processors is textbook.]

**Grewe and O'Boyle, "A Static Task Partitioning Approach for Heterogeneous Systems Using OpenCL"** (CC 2011, [doi:10.1007/978-3-642-19861-8_16](https://doi.org/10.1007/978-3-642-19861-8_16)) [S: record and abstract fragments: "purely static approach based on predictive modelling and program features"]; **Grewe, Wang, O'Boyle, "Portable mapping of data parallel programs to OpenCL for heterogeneous systems"** (CGO 2013, [doi:10.1109/CGO.2013.6494993](https://doi.org/10.1109/CGO.2013.6494993)) [S: record]; **Cummins et al., "End-to-End Deep Learning of Optimization Heuristics"** (PACT 2017, [doi:10.1109/PACT.2017.24](https://doi.org/10.1109/PACT.2017.24)) [S: record; U: it reuses the Grewe et al. CPU/GPU mapping task as a benchmark]. Machine-learned classifiers that predict "CPU or GPU" (or a split) from static code features such as operation counts, memory accesses, and data transfer size relative to computation. Accuracy is reported per machine pair; a model trained on one CPU/GPU pair must be retrained for another, which is the portability problem the stress test avoids. What we take: the feature list confirms what the compiler must count (section 2.1); the classifier itself would be a learned heuristic inside the compiler, which the optimisation survey rules out (its section 8).

**Hayashi, Ishizaki, Koblents, Sarkar, "Machine-Learning-based Performance Heuristics for Runtime CPU/GPU Selection"** (PPPJ 2015, [doi:10.1145/2807426.2807429](https://doi.org/10.1145/2807426.2807429)) [S]. In a Java JIT, every parallel stream gets features recorded (loop range, instruction mix and more) and a supervised model trained offline picks CPU or GPU at run time. The closest published analogue of `@place(auto)` in a managed language; again the model is per machine.

**Jiménez, Vilanova, Gelado, Gil, "Predictive Runtime Code Scheduling for Heterogeneous Architectures"** (HiPEAC 2009, [doi:10.1007/978-3-540-92990-1_4](https://doi.org/10.1007/978-3-540-92990-1_4)) [S: record; U for content: history-based prediction of which processor a function runs faster on, per function and input]. Same idea as StarPU's history, at function granularity.

### 1.5 Compiler cost models and offloading in programming models

**Halide** (Ragan-Kelley et al., PLDI 2013, [doi:10.1145/2491956.2462176](https://doi.org/10.1145/2491956.2462176) [S: record]); **Mullapudi et al., "Automatically scheduling Halide image processing pipelines"** (TOG 2016, [doi:10.1145/2897824.2925952](https://doi.org/10.1145/2897824.2925952)) [S: record; U: an analytical cost model of arithmetic and memory traffic over groups of fused stages, with machine parameters such as cache size and a load cost]; **Adams et al., "Learning to optimize Halide with tree search and random programs"** (TOG 2019, [doi:10.1145/3306346.3322967](https://doi.org/10.1145/3306346.3322967)) [S]: beam search over schedules guided by a cost model that combines derived features with a learned part, trained on hundreds of thousands of random programs; with or without autotuning, about 2x the earlier autoscheduler. Relevance: Halide separates *what* (the algorithm) from *where and how* (the schedule), exactly like `@place` separates placement from semantics; its cost models decide fusion (residency in caches) for chains of stages, the CPU analogue of our device-residency chains. The learned model needs a large training corpus per target.

**TVM, AutoTVM and Ansor** (Chen et al., "Learning to Optimize Tensor Programs", NeurIPS 2018, [arXiv:1805.08166](https://arxiv.org/abs/1805.08166) [S]; Zheng et al., "Ansor: Generating High-Performance Tensor Programs for Deep Learning", OSDI 2020, [arXiv:2006.06762](https://arxiv.org/abs/2006.06762) [S]). Statistical cost models (gradient-boosted trees, a tree-GRU) rank candidate programs, with real measurements on the target closing the loop; transfer learning between workloads cuts search time 2-10x. Relevance: the pattern "cheap model ranks, measurement decides, model is updated from measurements" is the one we use (sections 2.7 and 3), but run offline and deterministic. Not used: their search is per operator and per target and takes minutes to hours.

**MLIR / IREE** (IREE repository, multi-device commits and design notes, 2024-2025) [S: commit messages and design notes, not reference documentation]. Placement is expressed by `#hal.device.affinity<@device>` attributes on operations; programs are expected to specify an affinity for every operation explicitly or implicitly, the first device being the default; transfers are explicit operations (`flow.tensor.transfer`, `stream.async.transfer`) with source and target affinities. No automatic profitability model was found. The design matches ours: placement as an attribute, transfers as explicit operations.

**OpenMP `target`** (OpenMP 5.2 specification; GCC libgomp documentation; Cornell and IBM course/compiler pages) [S]. The programmer offloads; an `if(expr)` clause falls back to the host when `expr` is false (the usual way to write a size threshold by hand); `OMP_TARGET_OFFLOAD=MANDATORY|DISABLED|DEFAULT` controls fallback when no device exists. The compiler itself has no portable profitability model; research models exist: **COMPOFF** (Mishra et al., IPDPSW 2022, [doi:10.1109/IPDPSW55747.2022.00074](https://doi.org/10.1109/IPDPSW55747.2022.00074)) [S], a neural network that predicts offloading cost at compile time (RMSE under 0.5 s on six variants of one kernel across GPUs), motivated by the observation that compilers use a "one-size-fits-all" cost function; the same group's OpenMP Advisor ([arXiv:2301.03636](https://arxiv.org/abs/2301.03636)) [S] adds data-transfer analysis. Our `@place(gpu)` plus the `n*` threshold is the automatic version of `target if(n >= N)`.

**SYCL** (SYCL 2020; Khronos SYCL reference; Intel oneAPI guide) [S]. Device choice by a *selector*: a function that scores each device; `default_selector_v` uses an "implementation-defined heuristic" (in LLVM's libsycl a fixed bonus for GPUs), with environment variables to restrict devices. A device-level, program-wide choice with no cost model of the code. **Kokkos** (Edwards, Trott, Sunderland, JPDC 2014, [doi:10.1016/j.jpdc.2014.07.003](https://doi.org/10.1016/j.jpdc.2014.07.003)) [S: record]: execution and memory spaces are template parameters chosen by the programmer or the build [U]; no automatic profitability model. **Polly-ACC** (Grosser, Hoefler, ICS 2016, [doi:10.1145/2925426.2926286](https://doi.org/10.1145/2925426.2926286)) [S: record; U: offloads suitable loop nests found by polyhedral analysis with transfers managed automatically]. Summary: production programming models leave the decision to the programmer (our `@place`) or to a fixed device heuristic; only research systems model profitability.

### 1.6 Unified and integrated memory

**Spafford et al., "The tradeoffs of fused memory hierarchies in heterogeneous computing architectures"** (Computing Frontiers 2012, [doi:10.1145/2212908.2212924](https://doi.org/10.1145/2212908.2212924)) [S: record and partial abstract: compares performance, power and programmability of AMD's Fusion APU's unified hierarchy against similar discrete GPUs]. **Landaverde et al., "An investigation of Unified Memory Access performance in CUDA"** (HPEC 2014, [doi:10.1109/HPEC.2014.7040988](https://doi.org/10.1109/HPEC.2014.7040988)) [S]: on-demand migration can beat full copies for some access patterns and small sizes, but "for the majority of applications and memory access patterns, the performance overheads associated with UMA are significant". **Zheng et al., "Towards high performance paged memory for GPUs"** (HPCA 2016, [doi:10.1109/HPCA.2016.7446077](https://doi.org/10.1109/HPCA.2016.7446077)) [S: record]: page-fault-driven migration costs and how to reduce them.

Platform documentation [S]: Vulkan exposes unified memory as a memory type that is both `DEVICE_LOCAL` and `HOST_VISIBLE` (Vulkan guide "Memory Allocation"; Vulkan Memory Allocator usage patterns); AMD's guide recommends `HOST_VISIBLE | HOST_COHERENT | HOST_CACHED` memory for GPU-to-CPU readback, as "the only memory type which supports cached reads by the CPU" (GPUOpen "Using Vulkan Device Memory"); Imagination's PowerVR guide says its platforms are all unified memory and its driver does not offer host-cached coherent types. Apple: the `shared` storage mode is the default on Apple silicon, CPU and GPU share system memory (Apple Metal documentation). WebGPU: reading results back needs a buffer created with `MAP_READ | COPY_DST`, a `copyBufferToBuffer` into it, and an asynchronous `mapAsync` (MDN, WebGPU explainer); uploads go through `writeBuffer` or a mapped staging buffer, so **a browser copies even on a unified-memory machine**. WebGPU dispatch cost: 24-71 µs native, 33-67 µs in Chrome, about 1 ms in Firefox (arXiv:2604.02344, verified earlier in [oxiscript-simd-gpu-design.md](oxiscript-simd-gpu-design.md) [V]).

Consequence for the model: "unified memory" is not one case. There are three link kinds: a **copy over a bus** (discrete GPU), a **copy within the same DRAM** (browser on any machine, or a driver without a zero-copy path), and **map/sync without copy** (Vulkan host-visible device-local, Metal shared). The model keeps one transfer term with per-path parameters, and adds a **bandwidth-sharing** term because CPU and GPU draw on the same DRAM.

### 1.7 Measurement methodology

**Kalibera and Jones, "Rigorous benchmarking in reasonable time"** (ISMM 2013, [doi:10.1145/2464157.2464160](https://doi.org/10.1145/2464157.2464160)) [S]: model where the variation comes from (builds, process starts, iterations) and repeat most where the uncertainty is; gives the number of repetitions per level needed for a target precision. **Georges, Buytaert, Eeckhout, "Statistically rigorous Java performance evaluation"** (OOPSLA 2007, [doi:10.1145/1297027.1297033](https://doi.org/10.1145/1297027.1297033)) [S: record]: confidence intervals instead of single best runs. **Hoefler and Belli, "Scientific benchmarking of parallel computing systems"** (SC 2015, [doi:10.1145/2807591.2807644](https://doi.org/10.1145/2807591.2807644)) [S: record; U: twelve rules, including reporting medians and nonparametric confidence intervals and checking the distribution]. **Wong et al., "Demystifying GPU microarchitecture through microbenchmarking"** (ISPASS 2010, [doi:10.1109/ISPASS.2010.5452013](https://doi.org/10.1109/ISPASS.2010.5452013)) [S: record]: microbenchmarks for latencies and throughputs of a GPU. OxiPerf already follows the first three ([../bench/oxiperf.md](../bench/oxiperf.md), D-35 Q-OP). For the stress test the relevant points: warm up, take medians over repeated runs, report a nonparametric confidence interval, stop when the interval is narrow enough or the time budget is spent, and record the coefficient of variation so a noisy profile is visible.

### 1.8 Online learning of placement

**Multi-armed bandits** (Auer, Cesa-Bianchi, Fischer, "Finite-time Analysis of the Multiarmed Bandit Problem", Machine Learning 2002, [doi:10.1023/A:1013689704352](https://doi.org/10.1023/A:1013689704352)) [S: record; UCB1 is textbook]. Choosing CPU or GPU for a region repeatedly, with noisy rewards, is a two-armed bandit; UCB1 bounds the regret (time lost to trying the worse arm) logarithmically in the number of calls. **OpenTuner** (Ansel et al., PACT 2014, [doi:10.1145/2628071.2628092](https://doi.org/10.1145/2628071.2628092)) [S: record; U: an ensemble of search techniques allocated by a bandit]. A search found no paper that applies a bandit to CPU/GPU placement of compiled code; the closest are reinforcement-learning kernel placement across several GPUs (arXiv:2505.23131, [S: abstract]) and contextual bandits in a 2026 thesis on multi-GPU task graphs ([S: table of contents only]). **Conflict with our rules:** a bandit inside the running program makes placement, timing and the report depend on history and noise, which D-49's reproducibility and the optimisation survey's "no nondeterministic search inside the compiler" forbid. Section 2.7 keeps the useful part (learning from measurements) offline and deterministic.

### 1.9 What carries over

| model | inputs from code | inputs from machine | handles transfers | handles chains | carries over to other machines |
|---|---|---|---|---|---|
| Roofline / cache-aware | ops, bytes | peaks, per-level bandwidth | no | no | yes (re-measure peaks) |
| Gables | work per block | per-block peaks, shared bandwidth | link as a block | no | yes, designed for SoCs |
| Gregg-Hazelwood categories | data flow | none (classification) | yes | yes (category by use) | yes |
| Boyer et al. | kernel sequence, data use | bus model | yes, ~8% error | yes | needs bus re-measure |
| LogGP / alpha-beta | message sizes | L, o, g, G | yes | no | yes; our data shows size dependence |
| Hong-Kim MWP/CWP | instruction counts, coalescing | 21 parameters | no | no | poorly |
| Qilin | none (black box) | training run per program | inside measurement | no | yes, by re-training |
| StarPU | data sizes | learned per kernel | yes (dmda) | task graph | yes, by calibration |
| Grewe / Hayashi / COMPOFF (ML) | static features | trained per machine | as a feature | no | poorly without retraining |
| Halide / TVM / Ansor | full schedule | learned + measured | memory hierarchy | yes (fusion) | per target |
| OpenMP `if`, SYCL selector, Kokkos | none | none | manual | manual | n/a (manual) |

The proposal combines the rows that need no per-program training: roofline per executor (with Gables' shared-bandwidth term), alpha-beta transfers measured at several sizes, Gregg-Hazelwood's "category depends on the chain" solved exactly as a shortest path (Stone), Qilin's affine projection for a single threshold, and StarPU-style history as the correction layer.

---

## 2. Proposed model for OxiScript

### 2.0 Where the model is allowed to act

The executor spec ([oxiscript-executor-model-spec.md](oxiscript-executor-model-spec.md), decision 6, Q-SIMD-12 and Q-SIMD-13) says: the runtime never inserts a transfer; the executor is a pure function of residency types, host facts, profile, target and edition constants; a size threshold may only choose between executors of the same accuracy class and residency domain; thresholds are fixed per edition. D-49 (newer) adds `@place(auto)` with a per-machine calibrated threshold and later a measured `auto`, and says the decision must count the transfer. The model fits both as follows [P]:

1. **`auto` chooses between two visible code paths**, never between "the same code with or without a hidden copy": the `standard` path, and a GPU path that is library or compiler-generated code with explicit `upload`, kernel(s), `download` (the `gpuMap` pattern of Q-SIMD-12, and the shape [8.3f](../roadmap/oxiscript.md#s-8-3f) `std/json` already plans). Both paths are in the build; the report states which ran and why, and every transfer appears as `OXS-P0306` as today.
2. **Only same-class switching is automatic.** Class E regions (integers, booleans, fixed point; the blur) may switch freely because both paths give identical bits. Float regions (class C on the GPU) switch only where a law or `@approx` gives permission ([D-49](../roadmap/oxiscript.md#d-49) item 4); otherwise `auto` stays on `standard` and the report says so. This also follows from KHP clause 8.2: a profile is supplied by the client and can be forged, so a profile must never be able to change what a program computes, only how fast.
3. **The threshold is a build constant derived from the profile**, so "pure function of host facts and profile" holds: the same source plus the same profile hash plus the same correction-file hash give the same `n*` and the same report. Whether per-machine constants are acceptable instead of per-edition constants (Q-SIMD-13) is an open question for the owner (section 5, Q1).
4. **`@place(standard|gpu)` bypasses the model; `@expect` checks it.** `@place(gpu)` on a machine without a GPU stays a compile error (D-49).
5. **Same residency domain at the boundary.** Both paths of an `auto` region have the same signature: host inputs in, host results out (or `Resident` in and out, when the program already holds resident data). The GPU path's `upload` and `download` are inside it, generated as visible code. At the call boundary the residency domain is therefore identical, which is what the executor spec's rule for size thresholds requires; what differs is only the internal route, which the report lists. If the owner reads the rule as forbidding even internal visible transfers chosen by a threshold, this is a spec amendment (part of Q1).

### 2.1 What the compiler computes for each region

A *region* `r` is a unit that can run on either executor: a function, a `parallel for`, a layer-0 combinator call, or a fused group of them. From verified IR the compiler derives, as functions of the region's size parameter `n` (usually an element count; symbolic, evaluated at run time):

| symbol | meaning | source |
|---|---|---|
| `W_c(r)` | operations of class `c` per element; classes: `int` (i32 ALU), `f32`, `f64`, `mem` (load/store issue), `special` (division, sqrt, transcendental library calls expanded) | IR operation counts in the region's body, loop trip counts from the checker |
| `Q(r, n)` | bytes the region reads and writes in its own memory (after reuse inside the region, e.g. a 3x3 stencil reads each pixel once from DRAM, not nine times, when the tile fits a cache) | access analysis: footprint of each array, stencil radius, reuse across iterations |
| `B_in(r, n)`, `B_out(r, n)` | bytes that must cross the boundary if the region runs on the other side from its inputs/outputs | sizes of `Resident` versus host arguments and results |
| `D(r)` | number of dispatches on the GPU path (after fusion) | kernel lowering |
| `K(r)` | the kernels the GPU path needs (for compile cost) | lowering |
| `class(r)`, `elig(r)` | accuracy class; GPU eligibility (R-EXE-3, `may_trap()`) | existing executor rules |
| `S(r)` | can the region be split into chunks so transfer overlaps compute (streaming)? | data-parallel without cross-chunk dependence |

These are the "static features" the ML papers use (operation mix, memory accesses, transfer size versus compute), but used in an equation instead of a trained classifier.

### 2.2 What the machine provides (from the profile)

Per executor `x` (`standard` in its variants scalar / SIMD / `p` threads, and each GPU device):

| symbol | meaning | measured by |
|---|---|---|
| `pi_x[c]` | sustained throughput of class `c` (operations/s) | stress test, per class, per variant |
| `beta_x(ws)` | memory bandwidth for working-set size `ws` (cache-aware: one value per level) | STREAM-like kernel at 3-4 sizes; CPU at 1 and all threads |
| `phi` | CPU fork/join cost for spreading a region over threads | empty parallel region |
| `p_eff` | effective parallel speedup at saturation (not the core count) | throughput at all threads / one thread |
| `lambda` | GPU dispatch cost (submit, run empty, wait) | empty dispatch, median |
| `kappa` | pipeline (shader) compile cost, per kernel | compile a small kernel, cold and warm cache |
| `t_up(B)`, `t_down(B)` | transfer time for `B` bytes on the runtime's actual path (staging, cached readback, browser `writeBuffer`/`mapAsync`) | 4 sizes per direction, interpolated |
| `mu` | map/sync cost on unified memory without copy | map and unmap a buffer, median |
| `rho` | fraction of DRAM bandwidth the CPU loses while the GPU streams (unified memory) | CPU bandwidth with and without a concurrent GPU copy kernel |
| `M_x` | usable device memory and maximum buffer size | Vulkan/WebGPU limits (KHP `vram_bytes` is not reliable on integrated GPUs, Annex B.8) |
| `sigma` | per-parameter dispersion (coefficient of variation or confidence interval) | the repetitions of the stress test |

### 2.3 Time of a region on one executor

Roofline with fixed costs. For the `standard` executor with `p` threads and SIMD variant `v`:

```text
T_std(r, n) = [p > 1] * phi
            + max( sum_c  W_c(r) * n / (p_eff(p) * pi_std,v[c]) ,
                   Q(r, n) / beta_std(p, ws(r, n)) )
```

For a GPU executor `g`, when inputs are on the host and outputs are wanted on the host:

```text
T_gpu(r, n) = kappa * K_cold(r)                       (pipelines not yet in the cache; 0 when warm)
            + D(r) * lambda
            + max( sum_c W_c(r) * n / pi_g[c] ,  Q(r, n) / beta_g )
            + X_in(r, n) + X_out(r, n)

X_in  = t_up(B_in(r, n))      on a copying link (PCIe, or browser on any machine)
      = mu                    on a zero-copy unified-memory link
X_out = t_down(B_out(r, n))   or mu, likewise
```

When `S(r)` holds and the runtime streams chunks (Gregg-Hazelwood's DS category), the sum of transfer and compute is replaced by `max(X_in, compute, X_out) + one chunk of each` [P]; the first model omits overlap (conservative: it can only make the GPU look slower than it is).

On unified memory the CPU and the GPU share DRAM, so `beta_g` is the same DRAM, and if the CPU keeps working while the GPU runs (a parallel chain, section 2.4), its bandwidth term uses `(1 - rho) * beta_std` [P, after Gables' shared-bandwidth bound].

The "core that feeds the GPU" (Qilin's `p/(p-1)`) matters only when CPU and GPU work at the same time; with the host waiting on the GPU, it does not appear.

### 2.4 Chains and residency

A chain is a sequence of regions `r_1 .. r_k` where each consumes the previous result (blur, then sharpen, then threshold). Each value has a residency state `s in {H, G}` (host, GPU device). Let `C(i, s)` be the cheapest time to finish `r_1 .. r_i` with the result of `r_i` in state `s`:

```text
C(0, H) = 0 ;  C(0, G) = t_up(B_0)           (input starts on the host; 0 if it is already Resident)
C(i, H) = min( C(i-1, H) + T_std(r_i),  C(i-1, G) + t_down(B_{i-1}) + T_std(r_i) )
C(i, G) = min( C(i-1, G) + T_gpu,res(r_i),  C(i-1, H) + t_up(B_{i-1}) + T_gpu,res(r_i) )
answer  = min( C(k, H),  C(k, G) + t_down(B_k) )      (result wanted on the host)
```

`T_gpu,res` is `T_gpu` without transfer terms. This is a shortest path with 2 states per step, `O(k)`; for a general data-flow graph of regions the two-executor problem is a minimum cut (Stone 1977), still polynomial. With a fixed per-region choice of GPU or CPU, the transfers that the optimum uses are exactly the ones a programmer would write with `upload`/`download` at the ends of a resident stretch, which is how the result stays visible: the chosen path is generated as explicit code and the report lists its transfers (`OXS-P0306`). Where the program already uses `Resident<T>`, residency is fixed by its types and the model has nothing to choose for those values (executor spec, decision 6).

**From the chain to a build constant.** When every region of the chain scales with the same size `n` (the usual case: an image pipeline, a batch of documents), each `C(i, s)` is piecewise affine in `n`, so the optimal plan changes only at a few sizes; the build computes those break points once from the profile and emits them as constants (in the common case one `n*` per chain, as in 2.6). When the regions scale with different sizes, the `O(k)` recurrence above runs at the call over constants fixed by the profile: still a deterministic function of the inputs and the profile, and still inserting no transfer, because both routes of every step are already generated code.

Break-even chain length, the simplest case (each step on the CPU costs `t_c`, on the GPU `t_k`, one upload `t_u` and one download `t_d`):

```text
GPU path wins with margin m  <=>  k * t_c >= (1 + m) * (t_u + t_d + k * t_k)
                             <=>  k >= k* = (1 + m) (t_u + t_d) / (t_c - (1 + m) t_k)     if t_c > (1 + m) t_k, else never
```

### 2.5 Machines without a GPU, integrated GPUs, browsers, NPUs

- **No GPU** (ESP32, the Eee PC, a server without a card): the profile's device list is empty, so no `gpu` term exists; `auto` is `standard`; `@place(gpu)` is a compile error. The same model still chooses **within** `standard`: threads pay off above `n*_par = phi / (b_1 - b_p)` (fixed cost over saved per-element time), and SIMD pays off above a small trip count (the SIMD design note's reports already treat `n < 8` as too small), so the same fixed-cost-over-saving rule gives its threshold. On single-core boards `p = 1` and only scalar versus SIMD (or SWAR, [D-28](../roadmap/oxiscript.md#d-28)) remains.
- **Discrete GPU over PCIe** (R7 260X): copying links, `t_up`, `t_down` dominant; residency decides.
- **Integrated GPU with zero-copy memory** (Intel, AMD APU, Apple, Raspberry Pi VideoCore via Vulkan on Pi 4/5 [U]): `X = mu`, much smaller than a copy; the GPU's bandwidth is the shared DRAM, so a memory-bound region gains little or nothing over all CPU cores, while a compute-bound one may gain. The model expresses this directly: with `beta_g ~ beta_std(all threads)`, the GPU wins only if `pi_g[c] > p_eff * pi_std[c]` for the dominant class.
- **WebGPU in a browser**: a copying link regardless of the hardware (`writeBuffer`, `mapAsync`), plus the browser's dispatch cost (up to about 1 ms in Firefox [V]) and asynchronous readback. These need a profile per browser and device, which a page cannot measure for itself under the owner's rule that the stress test is never run by a page script (Q3 in section 5).
- **NPUs and other accelerators** (future): one more executor row with `pi_x[c] = 0` for unsupported classes (making them ineligible), usually integer or reduced-precision classes only, which places NPU use under `@approx` (class A) by construction. Gables is the published template for this many-executor shape.

### 2.6 The decision rule: margin, pessimism, hysteresis

Times are close to affine in `n` once the fixed costs are separated: `T_std ~ a_s + b_s n`, `T_gpu ~ a_g + b_g n` (Qilin's form). The rule [P]:

1. **Pessimistic estimate.** Evaluate `T_gpu` with each GPU parameter at the slow end of its confidence interval and `T_std` with each CPU parameter at the fast end (from `sigma` in the profile). A noisy profile therefore makes the GPU less likely, never more.
2. **Margin.** Choose `gpu` for size `n` only if `T_std(n) >= (1 + m) * T_gpu(n)`, default `m = 0.5` (owner: "a clear advantage, e.g. over 1.5x"). The margin covers model error (published transfer-aware models: about 8-13% on their own machines; ours is unknown until section 4 is done), the cost of keeping the GPU busy for other work, and energy.
3. **Threshold.** With the affine forms:

```text
if b_s > (1 + m) b_g :  n* = ((1 + m) a_g - a_s) / (b_s - (1 + m) b_g)    (gpu for n >= n*; n* <= 0 means always gpu)
else                  :  never gpu
```

   The build emits `if (n >= n*) gpu-path else standard-path` with `n*` a constant (D-49 step 2). For regions with several size parameters, `n` is the byte count of the inputs. Where the affine fit is poor (section 4.1), `n*` is found numerically on the piecewise-linear `t_up`/`t_down` curves; it is still one constant.
4. **Hysteresis lives in the profile tool, not in the compiler.** When the stress test is re-run or a correction file is re-fitted, the tool that writes the file compares the new estimate with the stored one and keeps the stored value unless the new one leaves a band: a region's stored placement switches to GPU only if the new pessimistic speedup is above `1 + m_up`, and back only if it falls below `1 + m_down` (`m_up = m`, `m_down = m / 2` [P]); a stored threshold `n*` or parameter is replaced only if it moves by more than a set fraction (e.g. 25%). This stops a re-measured profile from flipping placements and reports back and forth, and the tool states what changed and why. The compiler never reads a previous build's placement.
5. **Reproducibility.** The compiler is a pure function of the IR, the profile (by hash), the correction file (by hash) and the edition constants (`m`). All are recorded in the 8.S4b report. Two machines with the same profile and correction file build the same program, whatever their build history. Without a profile, the static fallback is `standard` everywhere except where `@place(gpu)` says otherwise [P, conservative; the alternative is per-edition default constants, Q1].

### 2.7 Correction from run-time measurements

The placement report (8.S4b) records per region and call: executor, `n`, predicted time, measured time, transfer bytes. Correction happens **offline**, in a separate explicit step (a command such as `oxi placement calibrate`, name to be decided) [P]:

1. For each region and executor, the residual `e = ln(T_measured / T_predicted)` is collected per size bucket (StarPU-style history keyed by region and size).
2. The correction is a per-region, per-executor factor `theta = exp(mean of e)` with shrinkage toward 1 when there are few samples: posterior mean `sum(e) / (k + s2/s0_2)` with prior variance `s0_2` and measurement variance `s2` from the profile's noise (a normal-normal update). A correction is used only after `k >= k_min` samples (StarPU's "valid only after enough measurements").
3. The output is a correction file, hashed into the next build exactly like the profile; the step that writes it applies the hysteresis of 2.6.
4. **Exploration only in a calibration mode.** A region that always runs on `standard` never produces GPU measurements. In an explicit calibration run (the user's tool, bounded in time, like the stress test), both paths are timed on a few sizes per region (Qilin's training run); a UCB-style rule can choose which regions to spend the calibration budget on. Normal runs never explore. D-49's "trial first call" is therefore not done in normal runs; whether to allow it as an opt-in is Q4.

Parameter-level correction (re-fitting `pi`, `t_up`) is left to re-running the stress test; per-region factors absorb what the roofline does not model (latency-bound code, divergence, uncoalesced access: the effects Hong and Kim model explicitly).

---

## 3. The stress test

### 3.1 Minimal set and time budget

Run by the user's tool on the target (owner proposal), bounded in time and memory, once per machine and again when the hardware or driver changes. Each item: warm-up, then repetitions until the 95% confidence interval of the median is within 5% or the item's budget is spent; record median, interval and coefficient of variation (Kalibera-Jones, Hoefler-Belli). Sizes are capped by available memory.

| # | measures | how | parameters | budget |
|---|---|---|---|---|
| C1 | CPU throughput per class, scalar and SIMD, 1 thread and all threads | short dependent and independent chains of i32 add/mul, f32 mul-add (not fused), f64, in a register-resident loop; the SIMD variant on Wasm SIMD128 and native | `pi_std,v[c]`, `p_eff` | 0.5 s |
| C2 | CPU memory bandwidth by working set | STREAM-like triad at 3 sizes (inside L2, inside LLC, 4x LLC), 1 thread and all threads | `beta_std(p, ws)` | 0.5 s |
| C3 | fork/join | empty parallel region on all threads, median of 1000 | `phi` | 0.05 s |
| G1 | pipeline compile | compile one small kernel with an empty pipeline cache, then with a warm cache | `kappa` (cold, warm) | 0.2-1 s |
| G2 | dispatch | empty dispatch plus wait, median of 200 | `lambda` | 0.1 s |
| G3 | transfer curves | upload and readback of 64 KiB, 1 MiB, 16 MiB, 64 MiB on the runtime's actual path (staging buffer; readback through host-cached memory when the device offers it); both directions | `t_up(B)`, `t_down(B)` | 1 s |
| G4 | device-memory bandwidth | copy kernel over a resident 64 MiB buffer | `beta_g` | 0.2 s |
| G5 | GPU throughput per class | resident kernels: i32 ALU chain with wrapping operations (`+%`, `*%`; plain trapping `+` is GPU-ineligible under R-EXE-3), f32 mul-add chain; f64 only if the language allows it on GPU (today it does not) | `pi_g[c]` | 0.3 s |
| U1 | map/sync cost (unified memory only) | map and unmap a host-visible device-local buffer | `mu` | 0.05 s |
| U2 | bandwidth contention (unified memory only) | C2's all-thread triad while G4 runs | `rho` | 0.3 s |

Total: about 1 s for the CPU part and 2-4 s per GPU device, 3-6 s on a machine with one GPU, under a second on a machine without one. A reference kernel (the 3x3 blur on a resident 4096x4096 RGBA8 image, as proposed for KHP `compute_gops`) is kept as a **validation point**, not as a model parameter: the model must predict it from G4/G5 (section 4).

### 3.2 Mapping to the Koval Hardware Profile and its stage 5b proposal

| model parameter | KHP today | KHP stage 5b proposal | comment |
|---|---|---|---|
| `pi_std` per class, SIMD | `cpu.flags` (features only) | CPU `simd_mibs` (one SIMD kernel, all cores) | one number cannot give per-class and 1-vs-all-thread values; see 3.3 |
| `beta_std(1, DRAM)` | `memory.bandwidth_mbs` (single thread, 32 MiB copy) | | usable as the 1-thread DRAM point |
| `beta_std` by working set | `latency_ns_l1..ram` (latency, not bandwidth) | | latency helps for pointer-chasing regions only |
| `t_up(B)` | | `upload_mibs` (64 MiB, median) | one size cannot separate fixed cost from bandwidth (section 4.1) |
| `t_down(B)` | | `readback_mibs` (64 MiB, incl. map) | same; and the path matters |
| `lambda` | | `launch_us` | matches |
| `pi_g` | | `compute_gops` (blur over resident image) | a workload, not a class throughput; keep as validation point |
| invalidation | `kernel_version` | `driver_version` | matches |
| `M_g` | `gpu.devices[].vram_bytes` | | not reliable on integrated GPUs (Annex B.8) |
| link kind | `pcie_info` | | informative only; can belong to another card (Annex B.7); never derive bandwidth from it |

### 3.3 Proposed additional optional members (additive under KHP clause 9.1)

For the Koval owner to decide; names follow the stage 5b style, all optional, null when not measured [P]:

- Device: `transfer_points`: array of `{bytes, upload_us, readback_us}` at the G3 sizes (replaces the need for separate latency members and lets consumers interpolate); `readback_path`: `"host_cached" | "host_coherent" | "mapped" | null`; `pipeline_compile_ms` and `pipeline_compile_warm_ms`; `device_bandwidth_mibs` (G4); `compute_i32_gops` and `compute_f32_gflops` (G5); `unified_memory`: boolean, true when a memory heap is both device-local and host-visible and covers the device's memory; `map_us` (U1); `contention` (U2, fraction 0-1); `api`: `"vulkan" | "metal" | "webgpu" | ...`.
- CPU: `bandwidth_all_mbs` (C2, all threads, DRAM size), `fork_join_us` (C3), and per-class throughputs `int_gops_1t`, `f32_gflops_1t`, `simd_f32_gflops_1t`, and the all-thread equivalents (C1).
- Measurement metadata, per measured member or per object: `samples` and `cv` (coefficient of variation), so a consumer can apply the pessimistic rule of 2.6.
- A WebGPU profile (browser plus device) is a different producer (not `koval-probe`); whether KHP should describe it is Q3.

The profile hash recorded in the build should be taken over a canonical serialisation of the JSON (for example the JSON Canonicalization Scheme, RFC 8785 [U]) so that member order does not change it.

---

## 4. Validation plan

### 4.1 What our first measurement already says [R]

Data: [../stages/8.3c/bad-actor.md](../stages/8.3c/bad-actor.md), R7 260X, 3x3 blur, RGBA8, medians.

| image | upload | kernel | readback | GPU total | CPU 1 thread | CPU 4 threads |
|---|---:|---:|---:|---:|---:|---:|
| 1024x1024 (4 MiB) | 1.0 ms | 3.4 ms | 1.6 ms | 5.9 ms | 46.2 ms | 15.7 ms |
| 4096x4096 (64 MiB) | 21.8 ms | 10.0 ms | 60.9 ms | 92.6 ms | 753.9 ms | 203.4 ms |

Derived:

- Effective bandwidth: upload 3.9 GiB/s at 4 MiB but 2.9 GiB/s at 64 MiB; readback 2.4 GiB/s at 4 MiB but 1.0 GiB/s at 64 MiB. Fitting `alpha + B/beta` through the two points gives **negative** fixed costs (upload -0.39 ms, readback -2.35 ms). So per-byte cost grows with size on this path: one alpha-beta pair is falsified, and a single 64 MiB point (KHP 5b as proposed) would overstate small-buffer transfer cost by 1.4x (upload) to 2.4x (readback). Hence G3's four sizes. Possible causes (staging buffer reuse, write-combined memory read by the CPU, page mapping per call) are for the readback investigation now running.
- Kernel: affine fit 2.96 ms + 0.42 ms per megapixel. The intercept includes building the pipeline on every call (as the measurement notes say), so `kappa` and `lambda` are mixed in it; G1 and G2 separate them. Resident throughput: about 2.4 Gpixel/s.
- CPU, 4 threads: 3.2 ms + 11.9 ms per megapixel; 1 thread: 45.0 ms per megapixel (intercept about -1 ms, i.e. noise or a small non-linearity). Parallel efficiency 3.7x of 4 at 4096x4096 but 2.9x at 1024x1024, consistent with a fork/join cost `phi` of a few ms.

Predictions from these numbers with margin `m = 0.5` (each is a test for the measurements now running):

1. **One-off blur, 4096x4096**: GPU 92.6 ms against the naive CPU 203.4 ms is 2.2x, so `auto` picks the GPU. With an optimised CPU that is `s` times faster than the naive one, the GPU stays chosen only while `203.4 / s >= 1.5 * 92.6`, i.e. `s < 1.46`. If the improved readback reaches the upload rate (21.8 ms instead of 60.9 ms), the limit becomes `s < 2.53`. Any realistic SIMD baseline (several times faster, per the measurement notes) therefore flips the **one-off** blur to `standard`.
2. **Chain of resident blurs** (kernel without the pipeline build, `t_k ~ 7.0 ms` [P: assumes the intercept is pipeline build], transfers once, `t_u + t_d = 82.7 ms`): break-even `k*` with `m = 0` / `m = 0.5`: naive CPU 0.4 / 0.6 (one operation already pays); CPU 4x faster 1.9 / 3.1; 8x faster 4.5 / 8.3; 16x faster 14.6 / 57.6. The margin matters most exactly where the decision is close, which is its purpose.
3. **Sizes not measured** (affine extrapolation, to be checked; the transfer predictions are expected to be wrong in the direction of section 4.1, which is the point of checking): at 512x512 the transfer fit gives negative times, so it is unusable below the measured range and 512x512 is a test point, not a prediction (kernel fit 3.1 ms, CPU 4 threads 6.3 ms); 2048x2048 GPU kernel 4.7 ms, upload 5.2 ms, readback 13.5 ms, CPU 4 threads 53 ms; 8192x8192 (256 MiB; must fit the card's memory) GPU kernel 31 ms, upload 88 ms, readback 251 ms, CPU 4 threads 804 ms. Under the model the one-off GPU path stays ahead of the naive CPU at every size; against an optimised CPU the answer is set by prediction 1.

### 4.2 Plan

1. **Re-run the blur benchmark** with the improved readback path and the optimised CPU baseline (in progress), at 512, 1024, 2048, 4096 and 8192 pixels square, and with a chain of 1, 2, 4, 8, 16 resident blurs; separate pipeline build from dispatch (G1/G2).
2. **Fit the model only on the stress-test items** (section 3), never on the blur itself, then predict the blur and the chain. Report per case: predicted and measured time for each path, and the **decision**.
3. **Score decisions, not just times.** Metrics: decision accuracy (fraction of cases where the chosen path was the faster one), **regret** (`T_chosen / T_best - 1`, median and maximum), and time error of each path (median absolute relative error, for comparison with the 8-13% of Boyer et al. and Hong-Kim). Targets [P]: no case with regret above 50% (the margin), median regret under 5%.
4. **StackBlur (round R2)** (first scoring, provisional and a hypothesis until the clean night rerun: [../stages/8.3c/slice2-stackblur.md](../stages/8.3c/slice2-stackblur.md) section 5; the CPU baseline and the load are open questions there) and the next OxiPerf SIMD/GPU workloads (`json_parse` for 8.3f, a reduction, a GEMM tile) as held-out programs with different arithmetic intensity: the model must order them correctly (memory-bound ones stay on `standard` on unified memory, compute-bound ones go to the GPU).
5. **Other machines**, as they become available: llvmpipe (a "GPU" that is the CPU: the model must never choose it over `standard`, since `pi_g <= p_eff * pi_std` and transfers are pure overhead; a good sanity test), the Eee PC (no GPU: only the threads and SIMD decision), a WebGPU browser (Chrome and Firefox: dispatch cost), and later a unified-memory machine (Raspberry Pi 4/5 or an Intel/Apple laptop) and the ESP32-S3.
6. **Hysteresis test**: run the stress test ten times on one machine, each time letting the profile tool update the stored profile; the stored placement must not change between the ten resulting profiles for any region whose measured speedup is outside `[1 + m_down, 1 + m_up]`. Separately: two builds from the same profile and correction file on different machines give byte-identical placement reports.

---

## 5. Open questions

- **Q1 (owner): per-machine constants versus per-edition constants.** Q-SIMD-13 recommended fixed thresholds per edition so reports are reproducible; D-49 wants a threshold calibrated per machine. This note keeps reproducibility by hashing the profile into the build. Is that enough, or should the default build (no profile) use per-edition constants and only an explicit profile switch to calibrated ones? Recommendation: the latter.
- **Q2: splitting one region across CPU and GPU** (Qilin's `beta` split). It can win when both are comparable, but it doubles result-merging code and complicates the report. Recommendation: not in the first version; an 8.Lab card.
- **Q3: browsers.** A page may not run the stress test (owner rule). Options: a static WebGPU profile per browser family shipped with the toolchain, a profile the user's tool measures in that browser once, or `standard` by default on the web with only `@place(gpu)`. Recommendation: `standard` by default, plus the measured profile when the user asks.
- **Q4: D-49's "trial first call".** Running both paths on the first call is exploration inside a normal run: timing and the report then depend on noise. Recommendation: only in the explicit calibration mode (2.7).
- **Q5: float regions.** Should a law that a reduction is associative within a tolerance (D-49 item 4) be enough to let `auto` move a class C region, or is an explicit `@approx` also needed? This is a semantics question, not a cost question.
- **Q6: energy.** Add the energy roofline (Choi et al.) as a second objective for battery devices? It needs two more constants per executor, which only a power meter or RAPL-like counters provide.
- **Q7: the KHP additions** of section 3.3 are a proposal to the Koval owner; until adopted, the model reads what stage 5b provides and falls back to the conservative rule where a member is missing.
- **Q8: which IR facts are cheap enough.** `Q(r, n)` with reuse needs stencil and footprint analysis; until 8.3d has it, the compiler can use the no-reuse upper bound (every access hits memory), which only makes the GPU look better for memory-bound code, so the margin must cover it.

## 6. Papers whose full text would change a conclusion (for the lead to fetch)

| paper | DOI | what it would settle |
|---|---|---|
| van Werkhoven et al., Performance Models for CPU-GPU Data Transfers (CCGrid 2014) | [10.1109/CCGrid.2014.16](https://doi.org/10.1109/CCGrid.2014.16) | exact transfer and overlap equations; whether it observed size-dependent bandwidth like ours |
| Boyer, Meng, Kumaran (IPDPSW 2013) | [10.1109/IPDPSW.2013.236](https://doi.org/10.1109/IPDPSW.2013.236) | their PCIe model's form and how the data-usage analyser handles kernel sequences |
| Spafford et al., fused memory hierarchies (CF 2012) | [10.1145/2212908.2212924](https://doi.org/10.1145/2212908.2212924) | measured zero-copy versus copy costs and contention on an APU: values for `mu` and `rho` |
| Augonnet, Thibault, Namyst, calibration (Euro-Par 2009 workshops) | [10.1007/978-3-642-14122-5_9](https://doi.org/10.1007/978-3-642-14122-5_9) | how many samples make a history model valid; their observed prediction errors |
| Grewe, Wang, O'Boyle (CGO 2013) | [10.1109/CGO.2013.6494993](https://doi.org/10.1109/CGO.2013.6494993) | the feature list and how often an analytical model would have agreed with their classifier |
| Hayashi et al. (PPPJ 2015) | [10.1145/2807426.2807429](https://doi.org/10.1145/2807426.2807429) | the features that mattered for CPU/GPU selection in a JIT, and their accuracy |
| Choi et al., energy roofline (IPDPS 2013) | [10.1109/IPDPS.2013.77](https://doi.org/10.1109/IPDPS.2013.77) | the constants needed for Q6 |
| Hill, Janapa Reddi, Gables (HPCA 2019) | [10.1109/HPCA.2019.00047](https://doi.org/10.1109/HPCA.2019.00047) | the exact shared-bandwidth formula for 2.3 and 2.5 |
| Stone (IEEE TSE 1977) | [10.1109/TSE.1977.233840](https://doi.org/10.1109/TSE.1977.233840) | the exact statement of the two-processor min-cut result cited in 2.4 |
| Ilic, Pratas, Sousa (IEEE CAL 2014) | [10.1109/L-CA.2013.6](https://doi.org/10.1109/L-CA.2013.6) | the per-level ceilings as used for `beta_std(ws)` |

## Owner decisions (2026-12-03, [D-54](../roadmap/oxiscript.md#d-54))

- Q1: `auto` placement rests on measurement; no fixed per-edition thresholds as the basis.
- Q3: in the browser the default is `standard`; the profile is measured on request by the user's tool, never by a page.
- Q4: calibration is a step of compilation. The compiler runs the stress test itself on the build machine; the measurements stay inside the compiler (an internal cache at most) and never reach the program or its output; no trial first call during a normal run. Cross-compilation uses a hardware profile measured on the target (D-53). Reproducible builds reuse the previous build's placement.
- Calibration levels (owner 2026-12-03): `--calibrate=quick|standard|thorough`, `standard` by default; a quicker level means wider confidence intervals and therefore a larger decision margin; the cache keeps the most exact result per hardware and driver.
