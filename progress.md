# Rustudio Android (`v1.1.2r4`) — Fix de Viewport Negro en PowerVR Vulkan (Motorola Moto G56 5G)

## Dispositivo y entorno probado
- **Equipo:** Motorola Moto G56 5G (`bogota_gn`)
- **SO:** Android 16 (API 36)
- **GPU:** Imagination Technologies `PowerVR B-Series BXM-8-256`
- **API gráfica:** Vulkan `1.3.303` (driver `PowerVR B-Series Vulkan Driver 25.1@6715691`)
- **Base de código:** `GoyDevv/Rustudio-Android` tag `v1.1.2r4` (rama local/fork `v1.1.2-r4`)

---

## Síntoma original
Al abrir cualquier plantilla (ej. *Baseplate*) con el backend **Vulkan**:
- La interfaz `egui`, los contornos de selección (`highlight`), los gizmos 3D (`adorn`) y el contador de FPS (70–100 FPS) funcionaban correctamente.
- **Todo el viewport 3D (cielo, grid, terreno, parts y texturas) se veía completamente negro.**
- En OpenGL ES el cielo y el sol sí se dibujaban, pero en Vulkan todo el render del mundo quedaba negro.

---

## Diagnóstico paso a paso
1. **Descartado `part_shade` / iluminación / PostFX fast-path:**
   - `RUSTUDIO_POWERVR_POSTFX=1` → seguía negro.
   - `RUSTUDIO_SHADE_DEBUG=normal` → seguía negro (ni el cielo ni normales se veían).
2. **Descartado formato HDR como causa única:**
   - `RUSTUDIO_HDR_FLOAT_RT=0` (`Rgba8Unorm`) → seguía negro.
   - `RUSTUDIO_DIAG_PASS=clear_hdr` (limpiar `hdr_view` a magenta) → seguía negro, demostrando que el fallo estaba en `postfx` al pasar `hdr_view` → `display_view`.
3. **Confirmación de `scene_pass`:**
   - `RUSTUDIO_DIAG_PASS=copy_hdr` (copiando `hdr` → `display` con `copy_texture_to_texture` sin ejecutar `postfx`) → **todo el mundo 3D se renderizó correctamente** en Vulkan.
4. **Causa raíz en `postfx.wgsl` (`vs_post`):**
   - `vs_post` declaraba un arreglo local de función (`var p = array<vec2<f32>, 3>(...)`) e indexaba dinámicamente con `@builtin(vertex_index)` (`p[vid]`).
   - El compilador SPIR-V de PowerVR Vulkan (`BXM-8-256`) fallaba silenciosamente con esa indexación dinámica de arreglo local en el vertex shader, dejando todos los pases de `postfx` en negro. (En cambio, `vs_sky` en `shader.wgsl` calculaba las coordenadas por aritmética directa y sí funcionaba).

---

## Fix exacto aplicado

### 1. `crates/rustudio-render/src/postfx.wgsl` — Líneas 56–64 (`vs_post`)
Se reemplazó el arreglo local indexado por `vid` por cálculo aritmético directo (igual que `vs_sky`):

```wgsl
@vertex
fn vs_post(@builtin(vertex_index) vid: u32) -> PostOut {
    let x = f32(i32(vid & 1u) * 4 - 1);
    let y = f32(i32(vid >> 1u) * 4 - 1);
    var out: PostOut;
    out.pos = vec4<f32>(x, y, 0.5, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}
```

### 2. `crates/rustudio-render/src/render.rs` — Línea 34 (`scene_hdr_format`)
Se excluyó `Rg11b10Ufloat` en GPUs PowerVR para usar `Rgba16Float` (probado y funcionando con `postfx` activo):

```rust
    } else if cfg!(target_os = "android")
        && caps.backend != wgpu::Backend::Gl
        && !caps.is_powervr()
        && caps.features.contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE)
    {
        wgpu::TextureFormat::Rg11b10Ufloat
```

### 3. `.github/workflows/android-apk.yml` (simplificación CI del fork)
- Se mantuvo únicamente la arquitectura `arm64` (`x64` y el job `build-32bit` comentados, junto con `release-android`).
- Si no está definido el secreto `ANDROID_SIGNING_PEM`, genera un keystore PKCS12 temporal con `openssl` y firma el APK `arm64-v8a` release con `apksigner` (v1+v2+v3) antes de subirlo como artefacto.

---

## Verificación
- Compilado en GitHub Actions (run `48196206043`) en modo `--release` (`arm64-v8a`) e instalado vía `adb` en el **Motorola Moto G56 5G** sin flags temporales (`debug.rustudio.env` vacío).
- Resultado visual confirmado: cielo, atmósfera/niebla, grid, Baseplate, SpawnLocation con decal y Parts semitransparentes renderizan correctamente en **Vulkan** con `postfx` activo.

---

## Segundo bug hallado (2026-12-09): *crash PowerVR al entrar a la plantilla* — backend **Vulkan** de `rustudio` **upstream 0.10.3** (repo G)

Contexto: el fix anterior (`vs_post`) dejaba el **mundo negro en Vulkan**, pero al probar en el **upstream real (`rustudio-org/rustudio` v0.10.3, branch `powervr-fix-ship` del repo diagnostico G)** se reencontro el **crash** original del Moto G56 5G: `GPU device lost ... Unexpected error variant (driver implementation is at fault)` en `gpu_health.rs:207`, justo tras el primer frame del viewport del template (*Baseplate*).

### Diagnóstico con logs (build de diagnostico, branch `diag-logs` del repo G)
- Instrumentation: `RUSTUDIO_PASS_LOG=1` → log de cada frame (`frame begin`), cada render pass (`scene pass viewport`, `render pass postfx image process`, ...), cada `pipeline ... building/built`, cada `submit N command buffer(s) / submit returned`, el shader postfx, los prewarms y el manejo del device lost.
- env file vía `adb shell` (`/sdcard/Android/data/io.github.rippelz.rustudio/files/test_env`, `NAME=VALUE` por linea) leido en `run_android` por `external_data_path()`; requiere `chmod 644` sobre el fichero.
- Resultado: **el primer frame del template ya muere**:
  - `[pass f1] frame begin → scene pass viewport (first=true last=true → render pass viewport → pipeline fs_part_opaque_low building/built → render pass postfx image process → submit 2 command buffer(s) → submit returned → device lost`.
  - El crash ocurre ~10-30 ms despues del submit del frame 1 (el frame 0 solo hace pipeline builds, sin render/submit).

### Bisect con toggles de diagnostico (todos NO evitaron el crash)
| Toggle | Resultado |
|---|---|
| `RUSTUDIO_NO_POSTFX=1` | **sigue crasheando** (scene pass + submit) |
| `RUSTUDIO_NO_SCENE=1` | **sigue crasheando** (postfx + submit) |
| `RUSTUDIO_NO_PREWARM=1` | **sigue crasheando** |
| `RUSTUDIO_RENDER_THREAD=0` (submit en hilo de llamada) | **sigue crasheando** |
| `RUSTUDIO_PIPELINE_CACHE=1` (cache de pipelines) | **sigue crasheando** |
| fix arrays locales `detile_noise`/`bloom_scene_sample` (mismo patron que `vs_post`) | **sigue crasheando** |
| `RUSTUDIO_LOWEND` / `NO_SPEC_PIPELINE` / `NO_PLAIN_PIPELINE` / `NO_DEPTH_PREPASS` / `NO_OCCLUSION` / `NO_HSR` | **sigue crasheando** |

### Hallazgo decisive (2026-12-09, build `powervr-fix-ship`) — CORREGIDO
- La corrida "control vivo" (NO_SUBMIT + NO_SCENE + NO_POSTFX) se hizo con un build que **aún no tenía** el toggle `NO_SUBMIT` (ese toggle se añadió después en el commit `d2fdc04`), así que el proceso **sí submite** y vivía: no era un control válido.
- Con el toggle `NO_SUBMIT=1` ya presente, el combo `NO_SUBMIT=1 + NO_SCENE=1 + NO_POSTFX=1` **todavia crashea**: el proceso muere en el frame 1 tras entrar al template. Conclusión: **cualquier submit de la sesión (incluso un encoder vacio) tumba el driver**; no hay forma de tener un frame sin submit en este build.
- Experimento warm-up: añadí un submit vacio en `Renderer::with_caps_inner` (commit `9aff5e6`) y, con `NO_SUBMIT=1 + NO_SCENE=1 + NO_POSTFX=1`, el proceso **tambien crasheo** → el warm-up es parte del trigger, no la solución. Se revirtió (commit `a75f0d7` en repo G, rama `powervr-fix-ship`).
- Conclusión actual: el **primer `vkQueueSubmit` del proceso** es lo que tumba al driver PowerVR BXM-8-256 (`VK_ERROR_UNKNOWN` → device lost). No hay workaround por toggles de contenido/shaders/postfx/prewarm; falta encontrar la diferencia con el fork H (mismo dispositivo) en la inicialización device/queue/surface/first submit.

### Proximos pasos sugeridos (pendientes)
1. Verificar si el submit vacío tambien mata (para aislar content vs. submit).
2. Si el primer submit es el trigger, probar warm-up de submit o reorden de inicializacion en `egui-wgpu`/renderer.

### RESUELTO (2026-12-09, ciclo de diagnóstico extendido en repo G)

Con el experimento decisivo (`RUSTUDIO_NO_SUBMIT=1` + `RUSTUDIO_NO_SCENE=1` + `RUSTUDIO_NO_POSTFX=1`):

- **El proceso quedo VIVO y sin `device lost`, con frames en marcha** (`[pass f1]` continuo, pipeline builds, submits deshabilitados).
- El combo `NO_SUBMIT=1` mataba el crash solo porque **no se ejecutaba ningun submit**.
- Todos los toggles de contenido / shaders / postfx / prewarm / hilo / pipeline-cache fueron descartados: el crash ocurría con **cualquier** submit activo, y no con ninguno.

**Hipotesis confirmada (a confirmar con build de warm-up):** el **primer `vkQueueSubmit` del frame 1 tras entrar al template** (Baseplate) es el que tumba al driver PowerVR (`VK_ERROR_UNKNOWN` → `device lost` → recover → re-crash en loop).

**Accion pendiente:** implementar y probar el **warm-up de submit** (`queue.submit` con encoder vacio + `poll(Wait)`) antes del primer frame real en `Renderer::with_caps_inner` (repo G, branch `powervr-fix-ship`, commit `9aff5e6`). Resultado del build: **en curso** (run `48393973680`).

**Estado del usuario:** NO se debe abrir PR upstream hasta que el warm-up de submit sea verificado en el dispositivo (esperar build `powervr-fix-ship` + test en Moto G56 5G + mundo no negro + FPS OK). El usuario insiste en que no se reporta nada a upstream hasta tener el fix confirmado 100%.

---

# Roadmap: Mesh Edit Mode & Herramientas de Modelado (UI + Core Rust + MCP)

Objetivo: convertir a **Rustudio** en un entorno todo-en-uno (crear juegos, UI, scripting, animación y **modelado 3D estilo Blender**), exponiendo cada herramienta tanto en la **UI táctil/desktop** como en **tools MCP** para que la IA pueda modelar con la misma precisión que un humano.

## Arquitectura base
- **Núcleo geométrico (`crates/rustudio-core/src/editable_mesh.rs`):** representación editable (`EditableMesh` con vértices, aristas, caras/polígonos, normales, UVs y grupos/materiales) independiente de la UI, apoyada en `mesh.rs` y `mesh_bvh.rs`.
- **Sincronización con escena y renderer:** conversión bidireccional entre primitivas (`Block`, `Sphere`, `Wedge`, `CornerWedge`, `Cylinder`), `MeshPart` y `EditableMesh`, recompilando buffers de render en tiempo real.
- **Paridad UI ↔ MCP (`src/mcp/`):** cada operación del núcleo se conecta tanto a los botones del ribbon de `Edit Mode` como a una tool MCP en `tools_extra.rs` / `exec_extra.rs`.

---

## Fases de implementación

### Fase 1 — Base de `Edit Mode` en UI + Selección y Transformación (Core + MCP)
- **UI (Ribbon + Viewport):**
  - Pestaña / modo **`Edit Mode`** en el ribbon superior (junto a `Plugins` / `+` o activable desde `Model`).
  - Conversión automática de primitiva (`Part`) o `MeshPart` seleccionado a malla editable al entrar a `Edit Mode`.
  - Selector de sub-elemento: **Vertex**, **Edge**, **Face**.
  - Renderizado de wireframe, vértices y caras seleccionadas en el viewport 3D + selección táctil/raycast usando `mesh_bvh.rs`.
  - Reutilización de los gizmos actuales (**Move**, **Rotate**, **Scale**) para transformar vértices, aristas o caras seleccionadas (incluyendo *Proportional Editing* opcional más adelante).
- **MCP:**
  - `mesh_enter_edit_mode` / `mesh_exit_mode`
  - `mesh_select_elements` (por índice, caja, normal o posición)
  - `mesh_transform_selection` (trasladar, rotar, escalar selección)
  - `mesh_get_topology` (inspeccionar vértices/aristas/caras actuales para que la IA razone sobre la malla)

### Fase 2 — Herramientas esenciales de modelado (Core + MCP)
- **Herramientas en barra de `Edit Mode`:**
  - **Extrude** (caras, aristas y vértices, extrusión por normal o eje).
  - **Inset** (caras individuales o región).
  - **Bevel** (aristas y vértices con segmentos y perfil).
  - **Subdivide** (subdivisión simple y suavizada).
  - **Loop Cut & Slide** (cortes de bucle en quads).
  - **Merge / Dissolve / Delete** (vértices al centro, por distancia, colapsar aristas/caras).
  - **Fill / Bridge Edge Loops** (cerrar caras y unir bucles).
  - **Normals & Shading** (recalcular normales afuera/adentro, voltear normales, Smooth / Flat shading).
- **MCP:**
  - `mesh_extrude`, `mesh_inset`, `mesh_bevel`, `mesh_subdivide`, `mesh_loop_cut`, `mesh_merge`, `mesh_fill`, `mesh_recalc_normals`.

### Fase 3 — Stack de Modificadores no destructivos (Core + MCP)
- **Modificadores:**
  - **Mirror** (ejes X/Y/Z, clipping y merge threshold).
  - **Subdivision Surface** (Catmull-Clark).
  - **Solidify** (grosor uniforme y offset).
  - **Array** (lineal, por offset relativo/constante o circular).
  - **Decimate / Triangulate** (optimización de polígonos para móvil/Roblox).
- **UI + MCP:**
  - Panel lateral de Modifiers con ordenamiento, toggle en vivo y botón **Apply**.
  - Tools MCP: `mesh_add_modifier`, `mesh_update_modifier`, `mesh_apply_modifier`, `mesh_remove_modifier`.

### Fase 4 — Editor UV, Pintura y Exportación (Core + MCP)
- **UVs:**
  - Proyecciones básicas (Box, Planar, Cylindrical, Smart UV Project) y *Unwrap* por *Seams* (costuras marcadas en aristas).
  - Visor/Editor 2D de UVs para ajustar islas y escalas.
  - Asistente/micro-IA para auto-empaquetado y unwrap limpio de UVs.
- **Pintura y exportación:**
  - Pintura de vértices / texturas directamente sobre la malla en el viewport.
  - Exportación limpia a `.obj` / `.glb` y guardado nativo dentro del proyecto `.rbxl` / `.rbxm`.
- **MCP:**
  - `mesh_mark_seam`, `mesh_uv_unwrap`, `mesh_uv_pack`, `mesh_export`.

---

## Registro de avances y bugs resueltos — Fase 1 (Edit Mode)

### Integración inicial (commits `d217536`, `5244a66`)
- **`crates/rustudio-core/src/editable_mesh.rs`:** núcleo `EditableMesh` en coordenadas locales (`vertices`, `faces`, `edges`), conversión desde primitivas (`Block`, `Wedge`, `CornerWedge`, `Cylinder`, `Sphere`) y `MeshData`, selección `Vertex`/`Edge`/`Face`, raycast (`ray_triangle`, `ray_segment_dist`), transformaciones (`translate_selection`, `scale_selection`, `rotate_selection`) y exportación OBJ (`to_obj_bytes`).
- **`src/mesh_edit.rs`:** estado `MeshEditState`, conversión de `Part` primitiva a `MeshPart` (`convert_part_to_meshpart`), sincronización a `assets::generated` + `MeshId`/`Size`/`CFrame`, picking y overlays en viewport.
- **`src/studio_ui.rs` & `src/studio_ribbon.rs`:** nueva pestaña **`Edit`** en el ribbon (`RibbonTab::Edit`) con botones `Edit Mode`, `Vertex`, `Edge`, `Face`, `Move`, `Scale`, `Rotate` y `Clear Sel` (incluyendo barra compacta y rails móviles).
- **`src/studio_actions.rs` & `src/viewport.rs`:** acciones `mesh_edit_toggle`, `mesh_edit_vertex`, `mesh_edit_edge`, `mesh_edit_face`, `mesh_edit_clear_sel`, integración con `gizmo_frame()`, `start_drag()`, `update_drag()`, `finish_drag()`, `clicked_by()` y `draw_mesh_edit_overlay()`.
- **`src/mcp/tools_extra.rs` & `src/mcp/exec_extra.rs`:** tools MCP `mesh_enter_edit_mode`, `mesh_exit_edit_mode`, `mesh_get_topology`, `mesh_select_elements` y `mesh_transform_selection`.

### Bugs encontrados en pruebas (Moto G56 5G) y resueltos
1. **Mover un vértice/arista/cara movía todo el bloque y Undo/Redo subía/bajaba el bloque (`15a32cd`, `e5a03b2`):**
   - *Causa:* `update_mesh_edit_drag` llamaba `set_props` en cada frame sumando `center` al `CFrame` acumulado y creando decenas de entradas en el historial Undo; además `gizmo_frame()` hacía fallback al bloque entero sin selección y `start_part_drag` capturaba arrastres sobre el cuerpo.
   - *Fix:* usar `set_prop_live` desde `drag_start_xf` durante el arrastre, grabar un único paso con `record_props` en `finish_mesh_edit_drag()`, desactivar `start_part_drag` en Edit Mode y ocultar gizmo si no hay sub-elementos seleccionados.
2. **Wireframe desplazándose al arrastrar un vértice + diagonales al re-entrar a Edit Mode + overlay en Play:**
   - *Causa:* `draw_mesh_edit_overlay` y `mesh_edit_gizmo_frame` usaban `sp.xf` (ya desplazado por `set_prop_live`) mientras `mesh.vertices` aún no se recentraba; además, al salir y volver a entrar a Edit Mode se re-parseaba el OBJ triangulado perdiendo los quads originales.
   - *Fix:* usar `drag_start_xf.unwrap_or(sp.xf)` durante el drag para mantener fijo el wireframe, guardar snapshots en `history_meshes` por `MeshId` para conservar quads limpios al re-entrar o hacer Undo/Redo, y ocultar overlays/gizmos cuando `self.game.play.is_some()`.
