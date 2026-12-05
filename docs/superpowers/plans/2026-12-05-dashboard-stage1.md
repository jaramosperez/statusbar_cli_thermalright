# Dashboard, etapa 1: vista, PC y Claude Code

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Vista `dashboard` en el binario Rust con CPU, GPU, RAM, VRAM, red, el bloque de Claude Code y el resumen HOY.

**Architecture:** El recolector de telemetría gana GPU (NVML) y red; `SystemTelemetry` gana campos opcionales. Un renderer nuevo, `renderer/dashboard.rs`, dibuja la vista con las primitivas de píxeles existentes. Las vistas actuales no cambian.

**Tech Stack:** Rust 2021, `image`, `sysinfo` 0.33, `nvml-wrapper` 0.10 (nueva).

**Spec:** `docs/superpowers/specs/2026-12-05-dashboard-view-design.md` (etapa 1). Las etapas 2 (otras IAs) y 3 (reproducción) tendrán su propio plan.

**Excepción a la constitución:** el principio VI pide el flujo Spec Kit. El usuario aprobó usar este plan corto en su lugar.

## Global Constraints

- 480×480, temas oscuro y claro, USB directo y TRCC.
- No subir los fps en reposo; PC y red se consultan con `FAST_POLL` (2 s), sin hilos nuevos.
- Dato ausente: `--`. Fuente desactualizada: se atenúa. Una fuente caída no congela ni rompe el panel.
- Los campos nuevos de `SystemTelemetry` se omiten del JSON cuando están vacíos, para no romper la compatibilidad con Python.
- No se toca el render Python ni el de las vistas existentes; `scripts/render_parity.py` sigue en verde.
- Cada tarea termina con `cargo fmt`, `cargo clippy --all-targets -- -D warnings` y `cargo test` en verde.
- Commits en la rama `002-rust-rewrite`, con `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Sin driver NVIDIA o con NVML fallando: GPU y VRAM muestran `--`, la app sigue (Tarea 1).
2. Adaptadores virtuales o filtros de Windows: no se suman ni duplican el tráfico (Tarea 2).
3. Suspensión, adaptador que aparece o desaparece, contador reiniciado: nunca un pico falso (Tarea 2).
4. Modelo o acción muy largos: se recortan, no pisan el estado ni salen del margen (Tarea 4).
5. Claude Code sin configurar o deshabilitado: la vista se dibuja igual (Tarea 4).

---

### Task 1: GPU y memoria en la telemetría

**Files:**
- Create: `src/collectors/gpu.rs`
- Modify: `Cargo.toml` (`nvml-wrapper = "0.10"`), `src/collectors/mod.rs`, `src/collectors/telemetry.rs`, `src/models.rs` (`SystemTelemetry`)

**Interfaces:**
- Produces, en `gpu.rs`:
  - `pub struct GpuSample { pub percent: Option<f64>, pub temp_c: Option<f64>, pub mem_used_mib: Option<u64>, pub mem_total_mib: Option<u64> }` (`Debug, Clone, Copy, Default, PartialEq`)
  - `pub type GpuRead = Box<dyn FnMut() -> Option<GpuSample> + Send>;`
  - `pub fn nvml_reader() -> GpuRead`: primera GPU; si NVML no inicializa devuelve siempre `None`.
- Produces, en `SystemTelemetry`: `gpu_mem_used_mib: Option<u64>`, `gpu_mem_total_mib: Option<u64>`, `ram_used_bytes: Option<u64>`, `ram_total_bytes: Option<u64>`, todos con `skip_serializing_if = "Option::is_none"`.
- Produces: `SystemTelemetryCollector::with_gpu(self, read: GpuRead) -> Self`. `new` no lee GPU; `Default` usa `nvml_reader()`.

- [ ] **Step 1: Pruebas que fallan** (en `telemetry.rs`)

```rust
fn collector() -> SystemTelemetryCollector {
    SystemTelemetryCollector::new("x", Box::new(|_| Some(serde_json::json!(
        {"Text": "GPU Core", "Value": "40.0 %"}))))
}

#[test]
fn gpu_reader_wins_over_lhm_and_fills_memory() {
    let mut c = collector().with_gpu(Box::new(|| Some(GpuSample {
        percent: Some(97.0), temp_c: Some(53.0),
        mem_used_mib: Some(14831), mem_total_mib: Some(16303),
    })));
    let t = c.poll();
    assert_eq!((t.gpu_percent, t.gpu_temp_c), (Some(97.0), Some(53.0)));
    assert_eq!((t.gpu_mem_used_mib, t.gpu_mem_total_mib), (Some(14831), Some(16303)));
    assert!(t.ram_used_bytes.unwrap() <= t.ram_total_bytes.unwrap());
}

#[test]
fn failing_gpu_reader_falls_back_to_lhm() {
    let t = collector().with_gpu(Box::new(|| None)).poll();
    assert!(t.available);
    assert_eq!(t.gpu_percent, Some(40.0));
    assert_eq!(t.gpu_mem_total_mib, None);
}

#[test]
fn empty_new_fields_are_not_serialized() {
    let v = serde_json::to_value(SystemTelemetry::default()).unwrap();
    assert!(v.get("gpu_mem_used_mib").is_none() && v.get("ram_total_bytes").is_none());
}
```

- [ ] **Step 2:** `cargo test telemetry` → FAIL (no compila: `GpuSample`, `with_gpu`).
- [ ] **Step 3: Implementar** lo de Interfaces. Cada campo de la muestra GPU que sea `Some` reemplaza al de LHM.
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** Commit `feat: GPU and memory metrics via NVML`.

### Task 2: Red

**Files:**
- Create: `src/collectors/network.rs`
- Modify: `src/collectors/mod.rs`, `src/collectors/telemetry.rs`, `src/models.rs`

**Interfaces:**
- Produces:
  - `pub fn is_physical_interface(name: &str) -> bool`
  - `pub struct NetMeter` (`Default`) con `pub fn sample(&mut self, counters: &[(String, u64, u64)], at: Instant) -> Option<(u64, u64)>`: entra `(nombre, total_recibido, total_enviado)`, sale `(bajada, subida)` en bytes/s.
  - `pub const NET_HISTORY: usize = 24;`
  - En `SystemTelemetry`: `net_down_bps: Option<u64>`, `net_up_bps: Option<u64>` (omitidos si `None`), `net_history: Vec<u64>` (bajada, más antiguo primero, omitido si vacío).
- El recolector lee `sysinfo::Networks` (`total_received` / `total_transmitted`), refrescando también la lista de interfaces.

Se excluye todo nombre que contenga, sin distinguir mayúsculas: `loopback`, `vethernet`, `virtual`, `vmware`, `virtualbox`, `hyper-v`, `bluetooth`, `tailscale`, `zerotier`, `wintun`, `vpn`, `tap-`, `isatap`, `teredo`, `filter`, `-0000`.

- [ ] **Step 1: Pruebas que fallan** (en `network.rs`)

```rust
#[test]
fn only_physical_interfaces_count() {
    for n in ["Wi-Fi", "Ethernet", "Wi-Fi 5"] { assert!(is_physical_interface(n), "{n}"); }
    for n in ["Loopback Pseudo-Interface 1", "vEthernet (WSL (Hyper-V firewall))",
              "Conexión de red Bluetooth",
              "Ethernet-WFP Native MAC Layer LightWeight Filter-0000"] {
        assert!(!is_physical_interface(n), "{n}");
    }
}

#[test]
fn rates_never_spike() {
    let mut m = NetMeter::default();
    let t0 = Instant::now();
    let at = |s| t0 + Duration::from_secs(s);
    let c = |n: &str, r, s| (n.to_string(), r, s);
    assert_eq!(m.sample(&[c("a", 1000, 100)], at(0)), None); // first sample
    assert_eq!(m.sample(&[c("a", 3000, 300)], at(2)), Some((1000, 100)));
    // a new interface with a big total adds nothing on its first sample
    assert_eq!(m.sample(&[c("a", 3000, 300), c("b", 9_000_000, 9)], at(4)), Some((0, 0)));
    // counter reset
    assert_eq!(m.sample(&[c("a", 10, 1), c("b", 9_000_000, 9)], at(6)), Some((0, 0)));
}
```

Y en `telemetry.rs`: tras 30 llamadas a `poll`, `net_history.len() <= NET_HISTORY`.

- [ ] **Step 2:** `cargo test network` → FAIL.
- [ ] **Step 3: Implementar.** Deltas por interfaz con `saturating_sub`; tiempo cero entre muestras devuelve `None`.
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** Commit `feat: network throughput telemetry`.

### Task 3: Vista dashboard con cabecera y bloque PC

**Files:**
- Create: `src/renderer/dashboard.rs`, `tests/dashboard.rs`
- Modify: `src/models.rs` (`LayoutMode::Dashboard`), `src/renderer/mod.rs`, `src/statusbar/models.py` (`dashboard = "dashboard"`; el canvas Python ya cae a `terminal`), `tests/render.rs` (añadir `Dashboard` a las listas de layouts)

**Interfaces:**
- Consumes: campos de las Tareas 1 y 2; `draw_pixel_bar`, `FontEngine`, `DARK_CLI`/`WHITE_CLI`.
- Produces:
  - `pub fn render_dashboard_at(fonts: &FontEngine, tools: &BTreeMap<ToolId, ToolStatus>, telemetry: &SystemTelemetry, profile: &DashboardProfile, anim_tick: u64, now: DateTime<Utc>) -> RgbImage`
  - `fn draw_bracket_bar(img, fonts, x, y, width, height, percent, is_thinking, anim_tick, pal)`: `[` y `]` en `muted`; la barra va de `x + 10` con ancho `width - 20`.
  - `fn draw_section(img, fonts, y, title, color, pal)`: cuadrado de 8 px, título y línea hasta x=468.
  - `pub fn format_rate(bps: Option<u64>) -> String`
  - `pub fn format_gib_pair(used_bytes: Option<u64>, total_bytes: Option<u64>) -> String`

Disposición (y = borde superior):

| Elemento | y | Detalle |
|---|---|---|
| Cabecera | 8 | `\| MI PANEL` en `coral`, línea, heartbeat, `HH:MM` local (igual que el HUD) |
| Sección `PC` (`purple`) | 38 | |
| CPU, GPU, RAM, VRAM | 56 + 22·i | rótulo x=12; `draw_bracket_bar` x=58, ancho 290, alto 14; valor alineado a x=468, color según `bar_colors` |
| RED | 144 | `↓ <rate>` en `blue_label` x=68, `↑ <rate>` en `purple` x=190, gráfico de `net_history` en x=300..468 escalado a su máximo, alto 16 |

Valores: CPU y GPU `59%  61°C` (sin temperatura: solo `59%`); RAM `83%  26/32G`; VRAM `14.5/15.9G` y su barra es usado/total. Sin dato: `--` y barra apagada.

- [ ] **Step 1: Pruebas que fallan** (`tests/dashboard.rs`)

```rust
#[test]
fn formats() {
    assert_eq!(format_rate(None), "--");
    assert_eq!(format_rate(Some(0)), "0 KB/s");
    assert_eq!(format_rate(Some(819_200)), "800 KB/s");
    assert_eq!(format_rate(Some(13_002_342)), "12.4 MB/s");
    const G: u64 = 1 << 30;
    assert_eq!(format_gib_pair(Some(26 * G), Some(32 * G)), "26/32G");
    assert_eq!(format_gib_pair(Some(15_551_000_000), Some(17_094_000_000)), "14.5/15.9G");
    assert_eq!(format_gib_pair(None, Some(G)), "--");
}
```

Regla de `format_gib_pair`: cada número con un decimal, sin `.0` final.

```rust
#[test]
fn pc_bars_follow_telemetry() {
    // render con LayoutMode::Dashboard, tema oscuro
    let full = render(&SystemTelemetry { cpu_percent: Some(59.0), ..Default::default() });
    assert_eq!(full.dimensions(), (480, 480));
    assert_eq!(full.get_pixel(68, 60).0, DARK_CLI.bar_green);       // CPU filled
    assert_eq!(full.get_pixel(68, 78).0, DARK_CLI.bar_muted_dim);   // GPU unknown
}
```

Añadir también: el tema claro usa `WHITE_CLI.bg` en el píxel (0,0).

- [ ] **Step 2:** `cargo test --test dashboard` → FAIL.
- [ ] **Step 3: Implementar** y despachar `LayoutMode::Dashboard` en `CanvasRenderer::render_at`.
- [ ] **Step 4:** `cargo test`, `uv run pytest`, `uv run python scripts/render_parity.py --out <tmp>` → PASS.
- [ ] **Step 5:** Commit `feat: dashboard layout with PC metrics`.

### Task 4: Bloque Claude Code y HOY

**Files:**
- Modify: `src/renderer/dashboard.rs`, `src/renderer/terminal.rs` (`draw_activity_band` pasa a `pub(crate)` y recibe `top: i32`; el HUD le pasa `BAND_TOP`), `tests/dashboard.rs`

**Interfaces:**
- Consumes: `ToolStatus`/`ToolDetails` de Claude, `format_compact_tokens`, `format_countdown`, `typed_prefix`.
- Produces: `fn draw_ai_block(img, fonts, y, status, profile, anim_tick, now, pal)`, que la etapa 2 reutiliza para cada aplicación.

Disposición:

| Elemento | y | Detalle |
|---|---|---|
| Sección `IA · CONTEXTO` (`blue_label`) | 175 | |
| Nombre y modelo | 196 | nombre en el color de la herramienta; modelo en `muted`; a la derecha acción (si piensa, con `typed_prefix`) o `inactivo`. Modelo recortado a 150 px, acción a 150 px |
| Contexto | 216 | `draw_bracket_bar` x=12, ancho 330, alto 14; a la derecha `51% 101K` (`context_used_percent`, `context_tokens_text` antes de `/`) |
| 5H y SEM | 236 | dos barras de 130×9 en x=34 y x=280, con `1% 3h23m` y `77% 2h`; reinicio solo si `show_reset_timers` |
| Línea | 376 | `divider` |
| Sección `HOY` (`bar_green`) | 386 | |
| TOK | 402 | `TOK: sesión · día/d · mes/m` |
| USD | 422 | `USD: $s · $d/d · $m/m` |
| Actividad 1h | 438 | `draw_activity_band(..., top = 438)`, solo si hay `activity_buckets` |

Conexión distinta de `Online`: nombre en `muted`. `claude_code` fuera de `enabled_tools`: no se dibuja el bloque ni HOY.

- [ ] **Step 1: Pruebas que fallan**

```rust
#[test]
fn claude_context_bar_and_thinking_animation() {
    // claude: Online, Thinking, context_used_percent Some(51.0)
    let a = render_tools(&tools, 0);
    assert_eq!(a.get_pixel(22, 220).0 != DARK_CLI.bg, true);
    assert_ne!(a.as_raw(), render_tools(&tools, 3).as_raw());
}

#[test]
fn long_texts_stay_inside_the_margin() {
    // active_model y current_action de 200 caracteres, Thinking
    let img = render_tools(&tools, 0);
    for y in 175..376 {
        for x in 470..480 { assert_eq!(img.get_pixel(x, y).0, DARK_CLI.bg, "({x},{y})"); }
    }
}

#[test]
fn renders_without_claude() {
    // por defecto (Unconfigured), mapa vacío y enabled_tools = [Cursor]
}
```

En la tercera, afirmar que con `enabled_tools = [Cursor]` toda la franja y=175..375 es `DARK_CLI.bg`, y que los otros dos casos devuelven 480×480.

- [ ] **Step 2:** `cargo test --test dashboard` → FAIL.
- [ ] **Step 3: Implementar.**
- [ ] **Step 4:** `cargo test` y `render_parity.py` → PASS (confirma que el HUD no cambió).
- [ ] **Step 5:** Commit `feat: Claude Code and today blocks on the dashboard`.

### Task 5: Selección de la vista y comprobación real

**Files:**
- Modify: `src/statusbar/web/index.html` (botón `data-layout="dashboard"`, texto `Dashboard PC + IA`), `README.md` (una línea sobre la vista y que es solo del binario Rust)

**Interfaces:** `--layout dashboard` ya lo da `clap::ValueEnum` desde la Tarea 3.

- [ ] **Step 1:** Botón y línea del README.
- [ ] **Step 2:** `cargo test` y `uv run pytest` → PASS.
- [ ] **Step 3:** Sin tocar el servidor instalado: arrancar `cargo run --release` con un perfil temporal (puerto 18481, `trcc_coexist`, `layout: dashboard`), esperar dos ciclos y guardar `/api/frame.png`. Revisar a ojo: GPU y VRAM coinciden con `nvidia-smi`, la red no marca 0 durante una descarga, nada se pisa. Detener el proceso.
- [ ] **Step 4:** Commit `feat: expose the dashboard layout in Control Studio`.
- [ ] **Step 5:** Mostrar el frame al usuario y **pedir permiso** antes de ejecutar `scripts\install-windows.ps1` (reemplaza el servidor en uso, respalda configs de los IDEs y reinstala hooks).
