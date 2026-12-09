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
