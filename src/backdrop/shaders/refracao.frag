// Preset "Refração": faixas prismáticas horizontais escalonadas com espectro
// azul -> ciano -> marfim -> laranja -> rubi sobre fundo escuro profundo.

void main() {
    vec2 uv = v_uv;
    float t = u_time;

    // 5 faixas horizontais de alturas variadas, inspiradas na referência.
    float y = uv.y;
    float band = 0.0;
    float band_offset = 0.0;
    float band_width = 1.0;
    float local_y = 0.0;

    if (y < 0.13) {
        band = 0.0;
        band_offset = -0.10 + 0.015 * sin(t * 0.22);
        band_width = 0.76;
        local_y = y / 0.13;
    } else if (y < 0.30) {
        band = 1.0;
        band_offset = -0.02 + 0.015 * cos(t * 0.19 + 0.7);
        band_width = 0.86;
        local_y = (y - 0.13) / 0.17;
    } else if (y < 0.58) {
        band = 2.0;
        band_offset = 0.07 + 0.018 * sin(t * 0.17 + 1.4);
        band_width = 0.96;
        local_y = (y - 0.30) / 0.28;
    } else if (y < 0.78) {
        band = 3.0;
        band_offset = -0.05 + 0.015 * cos(t * 0.20 + 2.1);
        band_width = 0.82;
        local_y = (y - 0.58) / 0.20;
    } else {
        band = 4.0;
        band_offset = 0.02 + 0.015 * sin(t * 0.18 + 2.8);
        band_width = 0.88;
        local_y = (y - 0.78) / 0.22;
    }

    // Inclinação sutil de refração dentro de cada lâmina horizontal.
    float slant = (local_y - 0.5) * -0.045;
    float sx = (uv.x - 0.5 - band_offset + slant) / band_width + 0.5;

    // Perfil do feixe espectral dentro de [0.16..0.82].
    float env = smoothstep(0.06, 0.24, sx) * (1.0 - smoothstep(0.68, 0.86, sx));
    float u = clamp((sx - 0.14) / 0.66, 0.0, 1.0);

    // Paleta prismática fiel: safira -> azul-cerúleo -> ciano -> creme-quente -> laranja -> magenta-rubi.
    vec3 spec = vec3(0.0);
    spec = mix(vec3(0.02, 0.09, 0.22), vec3(0.04, 0.30, 0.56), smoothstep(0.00, 0.28, u));
    spec = mix(spec, vec3(0.06, 0.62, 0.72), smoothstep(0.24, 0.48, u));
    spec = mix(spec, vec3(0.92, 0.86, 0.76), smoothstep(0.45, 0.62, u));
    spec = mix(spec, vec3(0.95, 0.42, 0.09), smoothstep(0.58, 0.78, u));
    spec = mix(spec, vec3(0.76, 0.04, 0.28), smoothstep(0.74, 0.94, u));

    // Atenuação sutil na costura entre lâminas para dar profundidade de vidro empilhado.
    float seam = smoothstep(0.0, 0.06, local_y) * smoothstep(1.0, 0.94, local_y);
    float beam = env * mix(0.86, 1.0, seam) * mix(1.0, 0.68, u_in_session);

    float grain = (bd_hash21(gl_FragCoord.xy * 0.85 + vec2(band * 11.3, 3.7)) - 0.5) * 0.032;

    // --- Versão escura (vidro prismático sobre preto abissal) ---
    vec3 dark_col = vec3(0.012, 0.013, 0.018);
    dark_col = mix(dark_col, spec * 0.92, clamp(beam, 0.0, 1.0));
    dark_col = clamp(dark_col + grain * (0.35 + 0.65 * env), 0.0, 1.0);

    // --- Versão clara (refração translúcida sobre papel branco-mineral) ---
    vec3 light_spec = mix(vec3(0.94), spec, 0.56);
    vec3 light_col = mix(vec3(0.968, 0.971, 0.978), light_spec, clamp(beam * 0.72, 0.0, 1.0));
    light_col = clamp(light_col + grain * 0.45, 0.0, 1.0);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
