# Dashboard, etapa 2: OpenCode, modelo local, Codex y Grok

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Barras con color propio en el dashboard, y el bloque `IA · CONTEXTO` del dashboard muestra las 3 aplicaciones de IA con actividad más reciente, entre Claude Code, Cursor, Antigravity, OpenCode (con el modelo local), Codex y Grok.

**Architecture:** Las aplicaciones nuevas no son `ToolId` (eso rompería la compatibilidad con Python, los hooks y `enabled_tools`). Se usa un modelo nuevo, `AiAppStatus`, y un recolector `AiAppsCollector` que el engine consulta cada `FAST_POLL` en el mismo hilo que la telemetría. El renderer recibe la lista mediante un método nuevo, `render_with_apps`; `render`/`render_at` delegan con una lista vacía, así ningún llamador existente cambia.

**Tech Stack:** Rust, `rusqlite` (ya está), `reqwest` blocking (ya está), `serde_json`.

**Spec:** `docs/superpowers/specs/2026-12-05-dashboard-view-design.md` (etapa 2). Base: etapa 1, rama `003-dashboard-view`.

## Datos verificados en el PC del usuario

| App | Fuente | Qué da |
|---|---|---|
| OpenCode | `~/.local/share/opencode/opencode.db`, tabla `session_message`, `type='assistant'`, índice `session_message_time_created_idx` | `data.model.{id,providerID}`, `data.time.{created,completed}`, `data.tokens.{input,output,reasoning,cache.read,cache.write}` |
| OpenCode | `~/.config/opencode/opencode.json` | `provider.<id>.name`, `.options.baseURL`, `.models.<model>.limit.context` |
| Strata | `GET <baseURL sin /v1>/metrics` | `live.state` (`generating`/`idle`), `live.phase`, `live.tok_s`, `engine.max_context` |
| Codex | `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl` (las viejas son `.jsonl.zst`, se ignoran) | líneas `token_count` (`info.last_token_usage.total_tokens`, `info.model_context_window`, `rate_limits.primary/secondary.{used_percent,resets_at}`), `turn_context` (`payload.model`), `task_started`/`task_complete` |
| Grok | `~/.grok/sessions/*/*/summary.json` | `current_model_id`, `updated_at` |
| Grok | `~/.grok/logs/unified.jsonl`, `msg == "billing: fetched credits config"` | `ctx.config.creditUsagePercent`, `ctx.config.currentPeriod.end` |

Grok no registra contexto usado: su barra de contexto queda en `--` (decisión ya aprobada en el diseño).

## Global Constraints

- Las mismas de la etapa 1 (480×480, temas, sin subir fps en reposo, `--` para dato ausente, una fuente caída no rompe nada, `cargo fmt`, clippy `-D warnings`, `cargo test`, `pytest` y `render_parity.py` en verde).
- **Privacidad:** de los registros de IA solo se extraen números, nombres de modelo y proveedor, y marcas de tiempo. En Codex y en el log de Grok se descarta cada línea que no contenga el marcador buscado *antes* de parsear JSON. Nada de prompts se guarda, se loguea ni se envía.
- Servidores locales: solo `127.0.0.1`/`localhost`/`::1`, timeout 300 ms. Una `baseURL` no local se ignora.
- OpenCode: base abierta solo lectura (`SQLITE_OPEN_READ_ONLY`), `busy_timeout` 200 ms, consulta acotada con `LIMIT`. Nunca bloquea a OpenCode.
- Aplicación visible solo con actividad en las últimas 24 h; máximo 3; la más reciente arriba; pensando cuenta como `now`.
- `AiAppStatus` vive solo en Rust. `/api/state` gana `ai_apps`, omitido si está vacío.
- Trabajo en una rama nueva `004-dashboard-ai-apps` creada desde `003-dashboard-view`.
- Commits con `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. Base de OpenCode bloqueada, ausente o con un esquema distinto: OpenCode no aparece, el resto sigue (Tarea 3).
2. Strata u otro servidor apagado o lento: la consulta no frena el ciclo de 2 s más de 300 ms (Tarea 3).
3. Codex sin sesión hoy ni ayer, o archivo a medio escribir (última línea cortada): no aparece o usa la última línea completa (Tarea 4).
4. Reloj o marcas de tiempo en el futuro: no cuentan como "más reciente" para siempre (Tarea 2).
5. JSON con campos faltantes o de otro tipo en cualquier fuente: el campo queda `None`, sin panic (Tareas 3–5).

---

### Task 1: Color propio y degradado B3 en las barras del dashboard

**Files:**
- Modify: `src/renderer/dashboard.rs`, `tests/dashboard.rs`

**Interfaces:**
- Produces, en `dashboard.rs`:
  - `pub fn tint_color(base: Color, i: i32, width: i32, pal: &TerminalPalette) -> Color`
  - `fn draw_tinted_bar(img, x, y, width, height, percent: Option<f64>, base: Color, is_thinking: bool, anim_tick: u64, pal)`: mismo dibujo que `draw_pixel_bar` (relleno por columnas, puntos de 2×2 cada 3 px, barrido claro al pensar) con `tint_color` en lugar de `gradient_color`. Sin porcentaje: puntos en `bar_muted_dim`, como hoy.
  - `draw_bracket_bar` gana `base: Color` y usa `draw_tinted_bar`. Las barras 5H/SEM también.
  - `pub fn ai_color(row_kind, pal) -> Color` en la Tarea 2; aquí, Claude usa `badge_claude`.

`tint_color` (posición `p = i / width`, enteros con la misma `mix` de `pixels.rs`, que se vuelve `pub(crate)`):
- `dark = mix(pal.bg, base, 30 %)`
- `p < 25 %`: `dark`
- `25 % ≤ p < 80 %`: `dark → base`, lineal
- `p ≥ 80 %`: `base → pal.text`, lineal hasta 35 % en `p = 100 %`

Colores: CPU `blue_label`, GPU `purple`, RAM `cyan_label`, VRAM `pink_model`, 5H `bar_amber`, SEM `cyan_label`. El rótulo y el valor de la derecha usan el mismo color base (valor en `muted` si no hay dato). Puntos de la parte vacía: `dark`.

- [ ] **Step 1: Pruebas que fallan**

```rust
#[test]
fn tint_is_flat_to_25_then_ramps() {
    let (pal, base, w) = (&DARK_CLI, DARK_CLI.purple, 400);
    let dark = tint_color(base, 0, w, pal);
    assert_eq!(tint_color(base, 99, w, pal), dark);
    assert_ne!(tint_color(base, 100, w, pal), tint_color(base, 200, w, pal));
    assert_eq!(tint_color(base, 320, w, pal), base);
    assert_ne!(tint_color(base, 399, w, pal), base); // lighter than base at the end
}
```

  Y cambiar `pc_bars_follow_telemetry`: el píxel de CPU (68,60) es `tint_color(DARK_CLI.blue_label, 0, 260, &DARK_CLI)`; GPU sin dato sigue en `bar_muted_dim`. En `claude_context_bar_and_thinking_animation`, el píxel (60,220) pasa a ser el tono de `badge_claude`.
- [ ] **Step 2:** `cargo test --test dashboard` → FAIL.
- [ ] **Step 3: Implementar.** `draw_pixel_bar` y la vista terminal no cambian.
- [ ] **Step 4:** `cargo test`, `render_parity.py` → PASS.
- [ ] **Step 5:** Commit `feat: per-bar colors with a progressive gradient on the dashboard`.

### Task 2: Modelo, orden y dibujo de varias aplicaciones

**Files:**
- Modify: `src/models.rs`, `src/renderer/mod.rs`, `src/renderer/dashboard.rs`, `examples/render_scenarios.rs` (campo opcional `ai_apps`, `#[serde(default)]`), `tests/dashboard.rs`

**Interfaces:**
- Produces, en `models.rs`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiAppId { OpenCode, Codex, Grok }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiAppStatus {
    pub app: AiAppId,
    pub model: Option<String>,
    pub thinking: bool,
    pub action: Option<String>,
    pub last_activity_at: Option<DateTime<Utc>>,
    pub context_used_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub primary_quota: Option<QuotaWindow>,
    pub secondary_quota: Option<QuotaWindow>,
    pub tok_per_sec: Option<f64>,
    /// Local server label, e.g. "Strata (local)".
    pub server: Option<String>,
}
```

  `Default` con `app: AiAppId::OpenCode`. `AiAppId::display_name()`: `OpenCode`, `Codex`, `Grok`.
- Produces: `CanvasRenderer::render_with_apps(&self, tools, telemetry, apps: &[AiAppStatus], profile, anim_tick, now) -> RgbImage`; `render_at` llama a este con `&[]`. `render_dashboard_at` gana el parámetro `apps: &[AiAppStatus]` tras `telemetry`.
- Produces, en `dashboard.rs`:
  - `pub enum AiRow<'a> { Tool(&'a ToolStatus), App(&'a AiAppStatus) }`
  - `pub fn select_ai_rows<'a>(tools: &'a BTreeMap<ToolId, ToolStatus>, apps: &'a [AiAppStatus], profile: &DashboardProfile, now: DateTime<Utc>) -> Vec<AiRow<'a>>`
  - `draw_ai_block` pasa a recibir `&AiRow`.

Reglas de `select_ai_rows`:
- Herramientas: solo las de `enabled_tools`. Momento = `now` si piensa; si no, el mayor entre `details.last_activity_at` y `activity_since`.
- Apps: momento = `now` si `thinking`; si no, `last_activity_at`.
- Un momento posterior a `now` cuenta como `now`. Sin momento, o anterior a `now - 24 h`: fuera.
- Orden: momento descendente; empate por orden fijo Claude, OpenCode, Codex, Grok, Cursor, Antigravity. Se toman 3.

Dibujo (bloques en y = 196, 256, 316):
- Nombre en color: Claude `badge_claude`, OpenCode verde agua (oscuro `[110, 220, 190]`, claro `[13, 148, 136]`, campo nuevo `teal` en `TerminalPalette`), Codex `secondary`, Grok `gold_label`, Cursor `badge_cursor`, Antigravity `badge_antigravity`. App sin pensar ni actividad en 10 min: nombre en `muted`.
- Barra: contexto. App: `context_used_tokens / context_window * 100`, texto `41% 106K` con `format_compact_tokens`. Cursor y Antigravity: su `primary_quota`, texto con prefijo `cuota `.
- Tercera línea: si hay `tok_per_sec` o `server`: `190 tok/s · Strata (local) · hace 2s` (`muted`, tok/s en `bar_green`, `hace` desde `last_activity_at`: `Ns`, `Nm`, `Nh`). Si no: las barras 5H/SEM de la etapa 1 con las cuotas de la fila.
- Estado a la derecha: si piensa, `action` (o `pensando`) con `typed_prefix`; si no, `inactivo`.
- Sin filas: no se dibuja la sección.

- [ ] **Step 1: Pruebas que fallan** (`tests/dashboard.rs`)

```rust
fn app(id: AiAppId, mins_ago: i64) -> AiAppStatus {
    AiAppStatus { app: id, last_activity_at: Some(now() - Duration::minutes(mins_ago)), ..Default::default() }
}

#[test]
fn rows_are_the_three_most_recent_within_a_day() {
    let tools = claude(|st| { st.activity = ActivityState::Idle;
        st.details.last_activity_at = Some(now() - Duration::minutes(30)); });
    let apps = [app(AiAppId::OpenCode, 1), app(AiAppId::Codex, 60),
                app(AiAppId::Grok, 5), app(AiAppId::Codex, 60 * 25)];
    let rows = select_ai_rows(&tools, &apps, &profile(), now());
    let names: Vec<_> = rows.iter().map(row_name).collect();
    assert_eq!(names, ["OpenCode", "Grok", "Claude Code"]);
}

#[test]
fn thinking_and_future_timestamps_rank_as_now() {
    let mut thinking = app(AiAppId::Codex, 600);
    thinking.thinking = true;
    let mut future = app(AiAppId::Grok, 0);
    future.last_activity_at = Some(now() + Duration::days(3));
    let rows = select_ai_rows(&BTreeMap::new(), &[future, thinking, app(AiAppId::OpenCode, 2)], &profile(), now());
    assert_eq!(rows.iter().map(row_name).collect::<Vec<_>>(), ["Codex", "Grok", "OpenCode"]);
}

#[test]
fn app_context_bar_is_drawn_from_tokens() {
    let mut oc = app(AiAppId::OpenCode, 0);
    oc.context_used_tokens = Some(131_072);
    oc.context_window = Some(262_144);
    let img = render_apps(&BTreeMap::new(), &[oc], 0);
    assert_eq!(img.get_pixel(60, 220).0, tint_color(DARK_CLI.teal, 38, 310, &DARK_CLI)); // filled
    assert_eq!(img.get_pixel(300, 220).0, tint_color(DARK_CLI.teal, 0, 310, &DARK_CLI)); // empty dot
}
```

  `row_name` es una función de prueba que devuelve el nombre visible de la fila. En la tercera prueba, si x=300 cae entre dos puntos del punteado, elegir un x con punto y anotarlo. Añadir también: con tres filas, nada se dibuja en x 470..480 entre y=175 y 376, y la franja y=366..375 es fondo.
- [ ] **Step 2:** `cargo test --test dashboard` → FAIL (no compila).
- [ ] **Step 3: Implementar.** Pruebas de la etapa 1 deben seguir pasando sin cambios.
- [ ] **Step 4:** `cargo test`, `render_parity.py` → PASS.
- [ ] **Step 5:** Commit `feat: rank and draw up to three AI apps on the dashboard`.

### Task 3: OpenCode y modelo local

**Files:**
- Create: `src/collectors/opencode.rs`, `src/collectors/local_llm.rs`
- Modify: `src/collectors/mod.rs`

**Interfaces:**
- Produces, en `opencode.rs`:
  - `pub struct OpenCodeProvider { pub name: Option<String>, pub base_url: Option<String>, pub context_limit: Option<u64> }`
  - `pub fn provider_for(config: &serde_json::Value, provider_id: &str, model_id: &str) -> OpenCodeProvider`
  - `pub fn read_opencode(db: &Path, config: Option<&serde_json::Value>, now: DateTime<Utc>, thinking_timeout_sec: u64) -> Result<Option<AiAppStatus>, String>`
- Produces, en `local_llm.rs`:
  - `pub struct LocalLlm { pub generating: bool, pub phase: Option<String>, pub tok_per_sec: Option<f64>, pub max_context: Option<u64> }`
  - `pub fn parse_strata_metrics(v: &serde_json::Value) -> LocalLlm`
  - `pub fn metrics_url(base_url: &str) -> Option<String>`: `None` si el host no es local; quita `/v1` final y añade `/metrics`.
  - `pub fn apply_local(status: &mut AiAppStatus, server_name: Option<&str>, llm: Option<&LocalLlm>)`

Reglas de `read_opencode`:
- Consulta: `SELECT time_created, data FROM session_message WHERE type = 'assistant' ORDER BY time_created DESC LIMIT 20`.
- Fila más nueva: da `model` (`data.model.id`), proveedor, `last_activity_at` (`time.completed`, si no `time_created`), y `thinking` = sin `time.completed` y creada hace menos de `thinking_timeout_sec`.
- Contexto: primera fila (de más nueva a más vieja) con `tokens`; `input + output + reasoning + cache.read + cache.write`.
- Ventana: `limit.context` del modelo en `opencode.json`; si no hay, `max_context` del servidor local (lo pone `apply_local`).
- Base inexistente: `Ok(None)`. Error de SQLite: `Err`.

`apply_local`: `server = name`; con métricas: `tok_per_sec`, `thinking |= generating`, `action = phase` si genera, `context_window` = `max_context` solo si estaba vacío.

- [ ] **Step 1: Pruebas que fallan.** En `opencode.rs`, con una base temporal (`tempfile`) creada con la tabla `session_message (id, session_id, type, seq, time_created, time_updated, data)`:

```rust
#[test]
fn context_comes_from_the_latest_message_with_tokens() {
    // rows: t=1000 completed with tokens {input:74, output:3386, reasoning:1424, cache:{read:106002, write:0}}
    //       t=2000 newer, no "completed", no tokens (in progress)
    let s = read_opencode(&db, Some(&config), at(2_005), 120).unwrap().unwrap();
    assert_eq!(s.context_used_tokens, Some(110_886));
    assert_eq!(s.context_window, Some(250_000));
    assert_eq!(s.model.as_deref(), Some("qwen4-35b-a3b-ud-q4_k_xl"));
    assert!(s.thinking);
}

#[test]
fn stale_unfinished_message_is_not_thinking() {
    assert!(!read_opencode(&db, Some(&config), at(2_000 + 600), 120).unwrap().unwrap().thinking);
}

#[test]
fn missing_db_is_none_and_wrong_schema_is_err() { /* path inexistente → Ok(None); tabla sin columna data → Err */ }
```

  Aquí `at(s)` es el instante `s` segundos tras el epoch del `time_created` (ms) de las filas, y `config` replica la estructura del `opencode.json` del usuario con `strata` → `limit.context: 250000`.

  En `local_llm.rs`:

```rust
#[test]
fn strata_metrics() {
    let v = json!({"engine": {"max_context": 262144},
                   "live": {"state": "generating", "phase": "writing a tool call: write", "tok_s": 190.8}});
    let l = parse_strata_metrics(&v);
    assert!(l.generating);
    assert_eq!((l.tok_per_sec, l.max_context), (Some(190.8), Some(262144)));
    assert_eq!(parse_strata_metrics(&json!({"live": {"state": 3}})).generating, false);
}

#[test]
fn only_local_servers() {
    assert_eq!(metrics_url("http://127.0.0.1:8081/v1").as_deref(), Some("http://127.0.0.1:8081/metrics"));
    assert_eq!(metrics_url("http://localhost:1234/v1/").as_deref(), Some("http://localhost:1234/metrics"));
    assert_eq!(metrics_url("https://api.example.com/v1"), None);
}
```
- [ ] **Step 2:** `cargo test --lib opencode local_llm` → FAIL.
- [ ] **Step 3: Implementar.**
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** Commit `feat: OpenCode and local model status`.

### Task 4: Codex

**Files:**
- Create: `src/collectors/codex.rs`
- Modify: `src/collectors/mod.rs`

**Interfaces:**
- Produces:
  - `pub fn latest_rollout(sessions_dir: &Path, now: DateTime<Local>) -> Option<PathBuf>`: el `rollout-*.jsonl` con mtime más nuevo en las carpetas `YYYY/MM/DD` de hoy y de ayer (hora local).
  - `pub fn parse_rollout(tail: &str, mtime: DateTime<Utc>, now: DateTime<Utc>, thinking_timeout_sec: u64) -> Option<AiAppStatus>`: `None` si no hay ninguna línea útil.
  - `pub fn read_codex(home: &Path, now: DateTime<Utc>, thinking_timeout_sec: u64) -> Option<AiAppStatus>`: lee los últimos 256 KiB del archivo.

Reglas de `parse_rollout`:
- Solo se parsean líneas que contienen `"token_count"`, `"turn_context"`, `"task_started"` o `"task_complete"`; las demás (y la primera, posiblemente cortada, o una que no parsea) se descartan.
- Última `token_count`: `context_used_tokens = info.last_token_usage.total_tokens`, `context_window = info.model_context_window`; `rate_limits.primary` → `primary_quota` etiqueta `5H`, `secondary` → `secondary_quota` etiqueta `WK`; `resets_at` en segundos epoch.
- Última `turn_context`: `model = payload.model`.
- `thinking`: el último evento de tarea es `task_started` y `now - mtime < thinking_timeout_sec`.
- `last_activity_at = mtime`.

- [ ] **Step 1: Pruebas que fallan**

```rust
const TAIL: &str = concat!(
    "ial\":\"cut line\"}\n",
    r#"{"type":"turn_context","payload":{"model":"gpt-6","cwd":"x"}}"#, "\n",
    r#"{"type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
    r#"{"type":"response_item","payload":{"type":"message","content":"token_count secret prompt"}}"#, "\n",
    r#"{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":59926},"model_context_window":475000},"rate_limits":{"primary":{"used_percent":6.0,"resets_at":1795913686},"secondary":{"used_percent":4.0,"resets_at":1796384749}}}}"#, "\n",
);

#[test]
fn rollout_tail_gives_context_quotas_and_state() {
    let s = parse_rollout(TAIL, mtime, mtime + Duration::seconds(5), 120).unwrap();
    assert_eq!((s.context_used_tokens, s.context_window), (Some(59_926), Some(475_000)));
    assert_eq!(s.model.as_deref(), Some("gpt-6"));
    assert_eq!(s.primary_quota.unwrap().used_percent, Some(6.0));
    assert_eq!(s.secondary_quota.unwrap().resets_at.unwrap().timestamp(), 1_796_384_749);
    assert!(s.thinking);
    assert!(!parse_rollout(TAIL, mtime, mtime + Duration::seconds(600), 120).unwrap().thinking);
}

#[test]
fn junk_tail_is_none() { assert!(parse_rollout("garbage\n{\"type\":", mtime, mtime, 120).is_none()); }

#[test]
fn latest_rollout_ignores_compressed_and_old_days() { /* tempdir: hoy/a.jsonl, hoy/b.jsonl.zst (más nuevo), hace 3 días/c.jsonl → hoy/a.jsonl */ }
```

  Nota: la línea `response_item` contiene el texto `token_count` pero su `payload.type` no lo es: debe ignorarse (comprobar `payload.type`, no solo la subcadena).
- [ ] **Step 2:** `cargo test --lib codex` → FAIL.
- [ ] **Step 3: Implementar.**
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** Commit `feat: Codex context and quota from session rollouts`.

### Task 5: Grok

**Files:**
- Create: `src/collectors/grok.rs`
- Modify: `src/collectors/mod.rs`

**Interfaces:**
- Produces:
  - `pub fn parse_summary(v: &serde_json::Value) -> AiAppStatus`: `app: Grok`, `model = current_model_id`, `last_activity_at = updated_at`.
  - `pub fn parse_credits(log_tail: &str) -> Option<QuotaWindow>`: última línea con `"billing: fetched credits config"`; etiqueta `WK`, `used_percent = creditUsagePercent`, `resets_at = currentPeriod.end`.
  - `pub fn read_grok(home: &Path) -> Option<AiAppStatus>`: `summary.json` con mtime más nuevo bajo `sessions/*/*/`, y `secondary_quota` de los últimos 256 KiB de `logs/unified.jsonl`. `thinking` siempre `false` (Grok no deja señal).

- [ ] **Step 1: Pruebas que fallan**

```rust
#[test]
fn summary_and_credits() {
    let s = parse_summary(&json!({"current_model_id": "grok-4.7", "updated_at": "2026-12-01T03:47:04.35Z"}));
    assert_eq!(s.model.as_deref(), Some("grok-4.7"));
    assert_eq!(s.last_activity_at.unwrap().to_rfc3339(), "2026-12-01T03:47:04.350+00:00");
    let log = concat!(
        r#"{"msg":"startup timing"}"#, "\n",
        r#"{"msg":"billing: fetched credits config","ctx":{"config":{"creditUsagePercent":1.0,"currentPeriod":{"end":"2026-12-07T03:17:18.729+00:00"}}}}"#, "\n");
    let q = parse_credits(log).unwrap();
    assert_eq!(q.used_percent, Some(1.0));
    assert_eq!(q.resets_at.unwrap().to_rfc3339(), "2026-12-07T03:17:18.729+00:00");
    assert!(parse_credits("{\"msg\":\"other\"}\n").is_none());
    assert_eq!(parse_summary(&json!({"updated_at": 5})).last_activity_at, None);
}
```
- [ ] **Step 2:** `cargo test --lib grok` → FAIL.
- [ ] **Step 3: Implementar.**
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** Commit `feat: Grok model, activity and weekly credits`.

### Task 6: Recolector, engine y comprobación real

**Files:**
- Create: `src/collectors/ai_apps.rs`
- Modify: `src/collectors/mod.rs`, `src/engine.rs`, `src/models.rs` (`StateSnapshot.ai_apps`, `#[serde(default, skip_serializing_if = "Vec::is_empty")]`), `tests/server.rs` (configs de prueba con `ai_apps: None`)

**Interfaces:**
- Produces:
  - `pub type AiAppsPoll = Box<dyn FnMut() -> Vec<AiAppStatus> + Send>;`
  - `pub struct AiAppsCollector` con `pub fn new(home: PathBuf, thinking_timeout_sec: u64, fetch: LhmFetch) -> Self` y `pub fn poll(&mut self, now: DateTime<Utc>) -> Vec<AiAppStatus>`. `Default` usa `dirs::home_dir()`, 120 s y un fetch HTTP con timeout de 300 ms (mismo estilo que `http_lhm_fetch`).
  - `EngineConfig.ai_apps: Option<AiAppsPoll>`; `production` lo rellena. `Shared.ai_apps: Vec<AiAppStatus>`. Se consulta con `run_poll("ai_apps", …)` en el hilo `poll-telemetry`, justo después de la telemetría (sin hilo nuevo). `render_once` llama a `render_with_apps`.

`poll`:
- OpenCode: `read_opencode`; si su proveedor tiene `baseURL` local, `metrics_url` → fetch → `parse_strata_metrics` → `apply_local` (con el `name` del proveedor). `opencode.json` se relee solo si cambió su mtime.
- Codex: `read_codex`. Grok: `read_grok`.
- Cada fuente aislada: un `Err` o un panic de una no afecta a las otras (log `debug` solo al cambiar de estado de error).

- [ ] **Step 1: Prueba que falla** (en `ai_apps.rs`): con un `home` temporal que tiene solo una base OpenCode válida y un `opencode.json` con `baseURL` `http://127.0.0.1:9/v1`, y un fetch que devuelve las métricas de Strata del ejemplo de la Tarea 3, `poll` devuelve exactamente un elemento, `OpenCode`, con `server = Some("Strata (local)")`, `tok_per_sec = Some(190.8)` y `thinking = true`.

  En `tests/server.rs`: con `ai_apps: Some(...)` que devuelve una app, `GET /api/state` incluye `ai_apps` con un elemento; con `None`, la clave no aparece.
- [ ] **Step 2:** `cargo test` → FAIL.
- [ ] **Step 3: Implementar.**
- [ ] **Step 4:** `cargo test`, clippy, `pytest`, `render_parity.py` → PASS.
- [ ] **Step 5:** Commit `feat: poll OpenCode, Codex and Grok for the dashboard`.
- [ ] **Step 6:** Prueba real sin tocar el servidor instalado: `target/release/statusbar.exe` con perfil temporal en el puerto 18481 (`trcc_coexist`, `dashboard`). Con OpenCode generando, guardar `/api/frame.png` y `/api/state`: OpenCode arriba con Strata, tok/s y contexto coherente con la base. Detener el proceso.
- [ ] **Step 7:** Mostrar el frame al usuario y **pedir permiso** antes de reinstalar con `scripts\install-windows.ps1`.
