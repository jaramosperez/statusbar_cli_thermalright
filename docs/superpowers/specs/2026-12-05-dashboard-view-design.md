# Vista "dashboard" 480×480: PC, IA y música

## Intención

El panel muestra hoy una herramienta a la vez y casi nada del PC. El usuario quiere ver de
un vistazo, sin cambiar de pantalla:

- CPU, GPU, memoria y red;
- qué aplicaciones de IA está usando y cuánto contexto lleva en cada una, incluidos los
  modelos locales que usa con OpenCode;
- qué está sonando o qué video está viendo, con su imagen.

Quiere conservar el estilo actual: barras de píxeles con degradado y puntos en la parte
vacía.

## Objetivos

- Una vista nueva `dashboard` con posiciones fijas (opción A de los mockups).
- Reutilizar el estilo del HUD actual: paleta, `draw_pixel_bar` (degradado
  verde→ámbar→rojo, puntos, barrido al pensar), corchetes, títulos de color, heartbeat.
- Funcionar en tema oscuro y claro, y en modo USB directo y TRCC.

## No objetivos

- La versión Python no recibe esta vista.
- Las vistas actuales no cambian.
- No se controla la reproducción de música; solo se muestra.
- No hay alertas, histórico largo ni configuración del orden de los bloques.

## Anti-objetivos

- Subir el uso de CPU o los fps en reposo.
- Leer, guardar o enviar contenido de prompts o conversaciones. De los registros de IA solo
  se usan números, nombres de modelo y de herramienta, y marcas de tiempo.
- Gastar tokens para averiguar el estado.
- Que una fuente caída congele o rompa el panel.

## Restricciones

- Windows 10/11, 480×480, binario Rust.
- Cada fuente es un recolector aislado (constitución, principio II).
- Verificable sin hardware USB, con estados simulados e imágenes renderizadas.
- `profile.json` es compartido con Python: con `layout: "dashboard"` la versión Python no
  debe usarse (o debe caer a `terminal` si se puede sin tocar su render).

## Enfoques

1. **Vista nueva solo en Rust (elegido).** Es lo que hoy maneja el panel por USB. Las demás
   vistas siguen disponibles. Python queda sin ella.
2. **Rust y Python idénticos.** Mantiene la paridad, con casi el doble de trabajo.
3. **Panel HTML capturado por TRCC.** Más fácil de diseñar, pero exige TRCC abierto y pierde
   el USB directo. Descartado.

La paridad visual con Python (`scripts/render_parity.py`) sigue valiendo para las vistas
existentes y no aplica a `dashboard`.

## Diseño

### Disposición (de arriba abajo)

| Bloque | y aprox. | Contenido |
|---|---|---|
| Cabecera | 0–34 | `\| MI PANEL ─── ▪ HH:MM`, con heartbeat |
| PC | 38–165 | barras CPU, GPU, RAM, VRAM; línea RED con ↓, ↑ y gráfico |
| IA · CONTEXTO | 175–372 | hasta 3 aplicaciones, ~62 px cada una |
| Inferior | 376–470 | reproducción actual, o resumen HOY si no hay |

Cada barra de PC lleva su valor a la derecha: CPU `% °C`, GPU `% °C`, RAM `% usado/total`,
VRAM `usado/total`.

Cada aplicación de IA lleva:

1. nombre, modelo y acción o estado;
2. barra de contexto con `%` y tokens;
3. barras 5H y SEM con tiempo de reinicio. Para un modelo local, en su lugar: tok/s,
   servidor y antigüedad.

### Colores de las barras (decidido el 2026-12-05, opción B3)

- Cada barra tiene su propio color, el mismo de su rótulo: CPU azul, GPU violeta, RAM cian,
  VRAM rosa; cada IA el color de su nombre; 5H ámbar, SEM cian.
- Degradado solo del color propio, sin ámbar ni rojo: tono oscuro fijo hasta el 25 % del
  ancho, aclara de forma pareja hasta el color base al 80 %, y hasta el 100 % se acerca un
  35 % al color del texto. La parte vacía son puntos en el tono oscuro.
- El aviso de llenado queda en el número, no en el color.
- Solo en la vista dashboard; la vista terminal no cambia.

### Contraste para luz de día (decidido el 2026-12-05)

- De día los grises y la parte vacía de las barras no se distinguían. El tema oscuro del
  dashboard usa grises claros: texto 255, secundario 235, apagado 215, divisores 140,
  barra sin dato 150.
- En fondo oscuro el degradado parte del 65 % del color propio (antes 30 %); el tema claro
  sigue en 30 %.
- Se aplica siempre, de día y de noche. La vista terminal y Python conservan su paleta.

### Nombres, GitHub y logos (decidido el 2026-12-05)

- Cabecera `WORKSTATION` (antes `MI PANEL`); sección `LLM · CTX` (antes `IA · CONTEXTO`).
- La sección LLM muestra las **2** aplicaciones más recientes (antes 3).
- En el espacio liberado, bloque `GITHUB`: calendario de contribuciones del último año
  (53 semanas × 7 días, 5 niveles de verde) y a la derecha total del año, hoy y racha de
  días seguidos. Fuente: `gh api graphql` con la sesión ya iniciada de `gh`, cada 30 min.
  Sin `gh` o sin sesión, el bloque no aparece.
- Reproductor: un ícono propio en pixel art del servicio junto al nombre de la app
  (Spotify, Amazon Music, YouTube, Edge, Chrome, Firefox; nota musical para el resto).
- Música en el navegador: Windows solo informa el navegador. El usuario instala Amazon
  Music como app (PWA de Edge o app de escritorio) para que se identifique; no se lee el
  título de las ventanas.

### Qué aplicaciones aparecen

- Candidatas: Claude Code, OpenCode, Codex, Grok, Cursor, Antigravity.
- Se muestran las 2 con actividad más reciente (eran 3) (la última arriba), solo si hubo actividad en
  las últimas 24 h. Con menos de 3, el espacio sobrante queda vacío.
- Si no se conoce el contexto, la barra se muestra apagada con `--`. En Cursor y Antigravity
  la barra muestra su cuota principal, rotulada como cuota.

### Fuentes

| Dato | Fuente |
|---|---|
| CPU, RAM | `sysinfo` (ya existe) |
| Temperatura CPU | LibreHardwareMonitor si está abierto; si no, se omite |
| GPU %, °C, VRAM | driver NVIDIA (NVML); LHM como respaldo |
| Red | contadores de interfaces físicas, sin loopback ni virtuales |
| Claude Code | recolector actual (contexto, 5H, SEM, acción, tokens, USD) |
| OpenCode | `~/.local/share/opencode/opencode.db`, solo lectura, última respuesta con tokens; límite de contexto desde `opencode.json` |
| Modelo local | Strata `/metrics` (estado, fase, tok/s); Ollama, llama.cpp y LM Studio: solo lo que expongan |
| Codex | último `token_count` de la sesión activa en `~/.codex/sessions` (contexto, ventana, límites) |
| Grok | `~/.grok/sessions`; **no confirmado** que guarde el uso de contexto. Si no, solo activo/inactivo |
| Música y video | controles multimedia de Windows: app, título, artista, posición, miniatura |

La base de OpenCode pesa más de 1 GB: las consultas deben ser acotadas (sesión más
reciente), nunca un recorrido completo, y no deben bloquear a OpenCode.

Los servidores locales se consultan solo en `127.0.0.1`, con tiempo de espera corto.

### Bloque inferior

- **Sonando:** portada 82×82, app, título, artista, barra de progreso y tiempo.
- **Pausado:** se mantiene 60 s con `⏸`, luego pasa a HOY.
- **Sin miniatura:** un cuadro con el color de la app.
- **Título largo:** se recorta con `…`.
- **HOY:** TOK, USD y gráfico de la última hora de Claude Code, como en el HUD actual.

### Sale respecto del HUD actual

Versión del CLI, contadores P/Sk/MCP, icono pixel en la cabecera, y TOK/USD/gráfico mientras
suena algo.

### Ritmo y fallos

- Reposo: 1 fps. Los fps activos se usan solo si alguna IA está pensando.
- PC, red y modelo local se consultan cada ~2 s; las demás fuentes con su cadencia actual o
  la que no pese.
- Dato ausente: `--`. Fuente desactualizada: se atenúa.

## Etapas

Cada una queda usable en el panel.

1. Vista, cabecera, bloque PC (CPU, GPU, RAM, VRAM, red), Claude Code y bloque HOY.
2. OpenCode y modelo local, Codex, Grok, y el orden por actividad.
3. Reproducción con portada.

## Verificación

- Pruebas de render con estados simulados: lleno, sin música, fuentes ausentes, textos
  largos, tema claro.
- Pruebas de cada recolector con archivos y respuestas de ejemplo, sin datos reales.
- Al cerrar cada etapa: frame real desde `/api/frame.png` y vista en el panel.
- Etapa 3: comprobar con Spotify, Amazon Music y YouTube en el PC del usuario.

## A criterio de quien lo construya

Píxeles exactos, nombres de módulos, librerías para NVML y controles multimedia, cómo
extender el modelo de estado (los `ToolId` actuales son tres) y cómo exponer la vista en CLI
y Control Studio.
