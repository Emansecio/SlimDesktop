// Preset "Ciano Estriado": sulcos canelados diagonais finos degradando de preto
// absoluto no topo até ciano-turquesa elétrico na base (antialiasing analítico sem moiré).

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;

    // Coordenada rotacionada a ~53 graus para as estrias diagonais nítidas.
    vec2 ap = vec2(uv.x * aspect, uv.y);
    float coord = ap.x * 0.62 + ap.y * 0.785;

    // Frequência calibrada para que cada estria tenha >= 4px na tela cheia e fique limpa em miniaturas.
    float target_px = 4.6;
    float cycles_h = max(36.0, floor(u_resolution.y / target_px));
    float phase = coord * cycles_h + sin(t * 0.25) * 0.35;

    // Perfil arredondado do canelado com antialiasing analítico (zero moiré).
    float f = fract(phase);
    float edge = clamp(1.25 / max(u_resolution.y / cycles_h, 2.5), 0.06, 0.32);
    float ridge = smoothstep(0.18 - edge, 0.50, f) * (1.0 - smoothstep(0.50, 0.82 + edge, f));
    ridge = mix(0.22, 1.0, ridge);

    // Gradiente vertical suave do topo escuro à base turquesa luminosa.
    float y = clamp(uv.y + 0.015 * sin(uv.x * 2.2 + t * 0.18), 0.0, 1.0);
    float rise = smoothstep(0.24, 0.98, y) * mix(1.0, 0.72, u_in_session);

    // --- Versão escura (preto puro -> azul-petróleo -> turquesa elétrico) ---
    vec3 grad = mix(vec3(0.010, 0.014, 0.018), vec3(0.03, 0.34, 0.44), smoothstep(0.28, 0.70, rise));
    grad = mix(grad, vec3(0.10, 0.86, 0.96), pow(smoothstep(0.42, 1.0, rise), 1.15));
    vec3 dark_col = grad * ridge;

    // --- Versão clara (papel branco-gelo no topo descendo para ciano canelado) ---
    vec3 lgrad = mix(vec3(0.965, 0.976, 0.984), vec3(0.46, 0.86, 0.94), pow(rise, 1.05));
    vec3 light_col = lgrad * mix(0.90, 1.0, ridge);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
