// Preset "Vórtice": anéis concêntricos de pontos em torno de um núcleo escuro central,
// dissolvendo-se para fora num campo estelar orgânico.

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;

    // Centro ligeiramente abaixo do meio na tela inicial, para enquadrar atrás do composer.
    vec2 center = vec2(0.5, mix(0.52, 0.50, u_in_session));
    vec2 p = vec2((uv.x - center.x) * aspect, uv.y - center.y);
    float r = length(p);
    float ang = atan(p.y, p.x);

    // 1) Anéis concêntricos de pontos (vórtice) entre o núcleo escuro e a coroa externa.
    // Respiração radial sutil e rotação quase imperceptível.
    float breath = 1.0 + 0.018 * sin(t * 0.45);
    float r_scaled = r * breath;

    // Passo radial variável: anéis mais apertados perto do núcleo, abrindo suavemente para fora.
    // Adapta a densidade entre miniaturas (FBO 288x180) e tela cheia para manter pontos finos sem aliasing.
    float detail = clamp(u_resolution.y / 720.0, 0.56, 1.0);
    float ring_freq = mix(60.0, 106.0, smoothstep(0.56, 1.0, detail));
    float ring_coord = pow(max(r_scaled, 0.0001), 0.78) * ring_freq - t * 0.35;
    float ring_idx = floor(ring_coord);
    float ring_f = fract(ring_coord) - 0.5;

    // Número de pontos cresce proporcionalmente ao raio do anel para manter espaçamento circular.
    float r_ring = pow(max((ring_idx + 0.5 + t * 0.35) / ring_freq, 0.001), 1.0 / 0.78);
    float n_dots = max(32.0, floor(r_ring * ring_freq * 5.25));
    float spin = t * (0.042 / (0.25 + r_ring));
    float ang_coord = (ang + spin + mod(ring_idx, 2.0) * (3.14159 / n_dots)) / 6.2831853 * n_dots;
    float dot_idx = floor(ang_coord);
    float ang_f = fract(ang_coord) - 0.5;

    // Corrige a distância tangencial vs radial para pontos redondos.
    float radial_step = 1.0 / (ring_freq * 0.78 * pow(max(r_ring, 0.02), -0.22));
    float tang_step = 6.2831853 * r_ring / n_dots;
    vec2 local = vec2(ang_f * tang_step, ring_f * radial_step) / max(radial_step, 0.0001);

    float seed = bd_hash21(vec2(ring_idx, dot_idx));
    float hole_mask = smoothstep(0.085, 0.145, r_scaled);
    float outer_fade = 1.0 - smoothstep(0.27, 0.54, r_scaled + (bd_vnoise(p * 5.0 + t * 0.08) - 0.5) * 0.09);

    // Pontos finos e nítidos na coroa intermediária, afinando nas bordas.
    float crown = exp(-pow((r_scaled - 0.24) / 0.135, 2.0));
    float dot_size = mix(0.14, 0.30, crown) * (0.72 + 0.36 * seed);
    float vortex_dot = (1.0 - smoothstep(dot_size * 0.52, dot_size, length(local))) * hole_mask * outer_fade;
    // Pequeno desbaste aleatório nas bordas externas para dissolver no campo estelar.
    float dissolve = smoothstep(0.25, 0.48, r_scaled);
    vortex_dot *= step(dissolve * 0.65, seed);

    // 2) Campo estelar externo (pontos orgânicos espalhados fora do núcleo).
    vec2 star_grid = p * mix(52.0, 74.0, detail) + vec2(t * 0.04, -t * 0.025);
    vec2 sc = floor(star_grid);
    vec2 sf = fract(star_grid) - 0.5;
    float sh1 = bd_hash21(sc);
    float sh2 = bd_hash21(sc + vec2(37.1, 19.7));
    vec2 star_off = (vec2(sh1, sh2) - 0.5) * 0.72;
    float star_d = length(sf - star_off);
    float star_twinkle = 0.72 + 0.28 * sin(t * 1.1 + sh1 * 6.28318);
    float star_r = mix(0.042, 0.095, sh2 * sh2);
    float star = (1.0 - smoothstep(star_r * 0.4, star_r, star_d)) * step(0.76, sh1) * star_twinkle;
    star *= smoothstep(0.16, 0.34, r);

    // Segunda camada mais fina de estrelas distantes.
    vec2 star_grid2 = p * mix(90.0, 128.0, detail) - vec2(t * 0.02, t * 0.03);
    vec2 sc2 = floor(star_grid2);
    vec2 sf2 = fract(star_grid2) - 0.5;
    float s2a = bd_hash21(sc2 + 11.3);
    float s2b = bd_hash21(sc2 + 73.9);
    float star2 = (1.0 - smoothstep(0.028, 0.075, length(sf2 - (vec2(s2a, s2b) - 0.5) * 0.7))) * step(0.84, s2a);
    star2 *= smoothstep(0.18, 0.36, r) * 0.55;

    float dots = clamp(vortex_dot * 0.86 + star * 0.72 + star2, 0.0, 1.0);
    // Suavização equilibrada na tela inicial e ainda mais calma durante conversas.
    dots *= mix(0.72, 0.45, u_in_session);

    // --- Versão escura ---
    vec3 dark_col = vec3(0.016, 0.017, 0.021);
    // Halo quase imperceptível sob a coroa de pontos.
    dark_col += vec3(0.045, 0.050, 0.062) * crown * hole_mask * outer_fade;
    dark_col += vec3(0.86, 0.88, 0.92) * dots;

    // --- Versão clara ---
    vec3 light_col = vec3(0.968, 0.971, 0.978);
    light_col = mix(light_col, vec3(0.22, 0.25, 0.31), clamp(dots * 0.65, 0.0, 1.0));

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
