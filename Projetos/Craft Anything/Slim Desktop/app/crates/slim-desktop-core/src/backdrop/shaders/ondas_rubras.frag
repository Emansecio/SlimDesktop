// Preset "Ondas Rubras": duas superfícies ondulantes de pontos vermelhão em perspectiva
// acima e abaixo de um corredor central escuro e calmo para leitura.

float ondas_sample_dots(vec2 p, float y_base, float dir, float t, float detail) {
    // Coordenada em profundidade suave em direção ao horizonte central.
    float depth = clamp((p.y - y_base) * dir, 0.001, 1.2);
    float persp = 1.0 / (0.14 + depth * 1.45);
    float fold = 0.22 * sin(p.x * 2.6 + t * 0.24 * dir + depth * 3.8)
               + 0.14 * cos(p.x * 4.4 - t * 0.18 + depth * 2.5);

    vec2 surf = vec2(
        p.x * (16.0 + 18.0 * detail) * (0.42 + 0.88 * depth) + fold * 1.35,
        (depth * 18.0 + fold * 2.2) * (0.72 + 0.55 * depth)
    );

    vec2 cid = floor(surf);
    vec2 cuv = fract(surf) - 0.5;
    // Espessura elíptica proporcional ao espaçamento local (sem distorção serrilhada).
    float fade_center = smoothstep(0.03, 0.22, depth);
    float r = mix(0.14, 0.34, smoothstep(0.05, 0.48, depth)) * fade_center;
    float d = length(vec2(cuv.x, cuv.y * 1.22));
    float aa = 0.08 / max(detail, 0.5);
    return (1.0 - smoothstep(r - aa, r + aa, d)) * fade_center;
}

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;
    float detail = clamp(u_resolution.y / 720.0, 0.56, 1.0);

    vec2 p = vec2((uv.x - 0.5) * aspect, uv.y);

    // Duas mantas ondulantes simétricas (topo e base), mantendo o centro livre e calmo.
    float w_mod_top = 0.055 * sin(p.x * 2.3 + t * 0.22) + 0.03 * cos(p.x * 4.1 - t * 0.15);
    float w_mod_bot = 0.055 * cos(p.x * 2.1 - t * 0.20 + 1.0) + 0.03 * sin(p.x * 3.8 + t * 0.16);

    float top_y = 0.44 + w_mod_top - u_in_session * 0.04;
    float bot_y = 0.56 + w_mod_bot + u_in_session * 0.04;

    float d_top = (uv.y < top_y) ? ondas_sample_dots(p, top_y, -1.0, t, detail) : 0.0;
    float d_bot = (uv.y > bot_y) ? ondas_sample_dots(p, bot_y,  1.0, t, detail) : 0.0;
    float dots = clamp(d_top + d_bot, 0.0, 1.0);

    // Sombreamento suave conforme a proximidade com o centro calmo.
    float mid_dist = abs(uv.y - 0.5);
    float tone = smoothstep(0.04, 0.42, mid_dist);
    float vis = dots * mix(0.92, 0.52, u_in_session);

    // --- Versão escura (carvão café + pontos vermelhão vibrante) ---
    vec3 dark_bg = vec3(0.105, 0.092, 0.088);
    vec3 dark_red = mix(vec3(0.58, 0.10, 0.04), vec3(0.98, 0.22, 0.05), tone);
    vec3 dark_col = mix(dark_bg, dark_red, vis);

    // --- Versão clara (papel marfim + ondas vermelhão) ---
    vec3 light_bg = vec3(0.974, 0.966, 0.960);
    vec3 light_red = mix(vec3(0.92, 0.56, 0.46), vec3(0.88, 0.22, 0.08), tone);
    vec3 light_col = mix(light_bg, light_red, vis * 0.72);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
