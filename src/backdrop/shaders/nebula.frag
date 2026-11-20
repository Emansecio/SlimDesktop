// Preset "Nebula": malha fina de micropontos cintilantes em diamante, transitando de roxo
// ultravioleta no topo por índigo profundo até verde-menta/turquesa elétrico na base.

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;

    // Malha rotacionada 45 graus (padrão de tecido/diamante luminoso da referência).
    vec2 ap = vec2(uv.x * aspect, uv.y);
    float s = 0.70710678;
    vec2 rot = vec2(ap.x * s - ap.y * s, ap.x * s + ap.y * s);
    float scale = 112.0;
    vec2 g = rot * scale;
    vec2 cid = floor(g);
    vec2 cuv = fract(g) - 0.5;

    // Cintilação orgânica suave por ponto + ondas diagonais de luminosidade.
    float h = bd_hash21(cid);
    float shimmer = bd_fbm(uv * vec2(4.2, 5.2) + vec2(t * 0.08, -t * 0.06));
    float twinkle = 0.55 + 0.45 * sin(t * 1.15 + h * 6.28318 + uv.x * 4.0 - uv.y * 3.0);

    // Faixa vertical de brilho: forte no topo ultravioleta e na metade inferior turquesa,
    // um degrau mais escuro e calmo na faixa central-superior (ótimo para leitura).
    float top_glow = exp(-pow(uv.y / 0.34, 2.0)) * 0.78;
    float bot_glow = smoothstep(0.38, 0.84, uv.y) * (1.0 - smoothstep(0.95, 1.06, uv.y) * 0.25);
    float energy = clamp(max(top_glow, bot_glow) * (0.45 + 0.95 * shimmer) * (0.65 + 0.55 * twinkle), 0.0, 1.25);

    float dot_r = mix(0.14, 0.34, clamp(energy * 0.85, 0.0, 1.0));
    float dot_mask = 1.0 - smoothstep(dot_r * 0.42, dot_r, length(cuv));
    // Variação de brilho entre pontos vizinhos para textura de LED / cristal cintilante.
    float sparkle = mix(0.45, 1.18, h * h);
    float lum = dot_mask * energy * sparkle;

    // Gradiente de cor da referência: ultravioleta -> índigo -> azul-safira -> turquesa-menta.
    vec3 c_violet = vec3(0.46, 0.18, 0.86);
    vec3 c_indigo = vec3(0.22, 0.24, 0.78);
    vec3 c_blue   = vec3(0.20, 0.52, 0.88);
    vec3 c_mint   = vec3(0.28, 0.88, 0.78);

    vec3 mesh_tint = mix(c_violet, c_indigo, smoothstep(0.12, 0.42, uv.y));
    mesh_tint = mix(mesh_tint, c_blue, smoothstep(0.42, 0.62, uv.y));
    mesh_tint = mix(mesh_tint, c_mint, smoothstep(0.60, 0.88, uv.y));

    // --- Versão escura ---
    vec3 dark_col = vec3(0.014, 0.015, 0.024);
    dark_col += mesh_tint * (0.045 * max(top_glow, bot_glow));
    dark_col += mesh_tint * lum * mix(0.88, 0.55, u_in_session);

    // --- Versão clara ---
    vec3 light_col = vec3(0.968, 0.972, 0.984);
    light_col = mix(light_col, mix(vec3(0.55, 0.38, 0.84), vec3(0.18, 0.64, 0.60), smoothstep(0.35, 0.82, uv.y)), clamp(lum * 0.42, 0.0, 1.0));

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
