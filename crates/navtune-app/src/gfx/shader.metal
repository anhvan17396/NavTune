// Every shape NavTune draws is one instanced quad. The fragment shader works out how much of each pixel the shape
// covers from its exact outline, so edges are smooth at any scale without multisampling, and a whole window is a
// single draw call in painter's order.
#include <metal_stdlib>
using namespace metal;

// Matches `Instance` in gpu.rs.
struct Instance {
    float4 quad;       // x0, y0, x1, y1: the pixels to visit, in points
    float4 clip;       // x, y, w, h of a box with corners of radius params.w; no box if that is 0
    float4 shape;      // box: x, y, w, h · segment: x0, y0, x1, y1
    float4 params;     // x, y: depend on the shape · z: rotation of a picture
    float4 axis;       // gradient: start and end · picture: u0, v0, u1, v1
    ushort4 colors[4]; // premultiplied
    ushort4 stops;
    uchar shape_kind;
    uchar paint_kind;
    ushort count;      // points used by polylines, polygons and areas
    uint first;
};

enum ShapeKind : uchar { Rectangle, RoundedBox, RoundedOutline, Segment, Polyline, Polygon, Area, Glyphs };
enum PaintKind : uchar { Solid, Linear, Radial, Picture, Cover, Backdrop, Video };

struct Varying {
    float4 position [[position]];
    float2 point;
    uint instance [[flat]];
};

struct View {
    float2 size; // in points
    float scale; // pixels per point
};

vertex Varying quad_vertex(uint corner [[vertex_id]], uint id [[instance_id]],
                           constant Instance *instances [[buffer(0)]], constant View &view [[buffer(1)]]) {
    float4 quad = instances[id].quad;
    Varying out;
    out.point = select(quad.xy, quad.zw, bool2(corner & 1, corner >> 1));
    out.position = float4(out.point / view.size * float2(2, -2) + float2(-1, 1), 0, 1);
    out.instance = id;
    return out;
}

static float box_distance(float2 p, float4 box, float radius) {
    float2 half_size = box.zw * 0.5;
    float r = min(radius, min(half_size.x, half_size.y));
    float2 q = abs(p - box.xy - half_size) - half_size + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

static float segment_distance(float2 p, float2 a, float2 b) {
    float2 pa = p - a, ba = b - a;
    return length(pa - ba * saturate(dot(pa, ba) / max(dot(ba, ba), 1e-8)));
}

// How much of a pixel lies between two parallel edges.
static float overlap(float at, float low, float high, float pixel) {
    return saturate((min(at + pixel * 0.5, high) - max(at - pixel * 0.5, low)) / pixel);
}

static float stroke_coverage(float distance, float width, float scale) {
    float outer = saturate(0.5 - (distance - width * 0.5) * scale);
    float inner = saturate(0.5 - (distance + width * 0.5) * scale); // lines thinner than a pixel stay faint
    return outer - inner;
}

static float4 gradient(constant Instance &shape, float t) {
    float4 stops = float4(shape.stops) / 65535.0;
    float4 color = float4(shape.colors[0]);
    for (int i = 0; i < 3; i++) {
        float span = max(stops[i + 1] - stops[i], 1e-5);
        color = mix(color, float4(shape.colors[i + 1]), saturate((t - stops[i]) / span));
    }
    return color / 65535.0;
}

// Hides the bands that slow gradients show with 8 bits per channel.
static float dither(float2 pixel) {
    return (fract(52.9829189 * fract(dot(pixel, float2(0.06711056, 0.00583715)))) - 0.5) / 255.0;
}

fragment float4 quad_fragment(Varying in [[stage_in]], constant Instance *instances [[buffer(0)]],
                              constant View &view [[buffer(1)]], constant float2 *points [[buffer(2)]],
                              texture2d<float> glyphs [[texture(0)]], texture2d<float> pictures [[texture(1)]],
                              texture2d<float> cover [[texture(2)]], texture2d<float> backdrop [[texture(3)]],
                              texture2d<float> video [[texture(4)]]) {
    constexpr sampler smooth(filter::linear, mip_filter::linear, address::clamp_to_edge);
    constant Instance &shape = instances[in.instance];
    float2 p = in.point;
    float scale = view.scale;
    float coverage = 1.0;

    switch (shape.shape_kind) {
        case Rectangle: {
            float2 high = shape.shape.xy + shape.shape.zw;
            coverage = overlap(p.x, shape.shape.x, high.x, 1.0 / scale) * overlap(p.y, shape.shape.y, high.y, 1.0 / scale);
            break;
        }
        case RoundedBox: { // a shadow fades out over params.y on both sides of its outline
            float distance = box_distance(p, shape.shape, shape.params.x);
            float blur = shape.params.y;
            coverage = blur > 0.0 ? 1.0 - smoothstep(-blur, blur, distance) : saturate(0.5 - distance * scale);
            break;
        }
        case RoundedOutline:
            coverage = stroke_coverage(abs(box_distance(p, shape.shape, shape.params.x)), shape.params.y, scale);
            break;
        case Segment:
            coverage = stroke_coverage(segment_distance(p, shape.shape.xy, shape.shape.zw), shape.params.y, scale);
            break;
        case Polyline: {
            constant float2 *line = points + shape.first;
            float distance = INFINITY;
            for (uint i = 1; i < shape.count; i++) distance = min(distance, segment_distance(p, line[i - 1], line[i]));
            coverage = stroke_coverage(distance, shape.params.y, scale);
            break;
        }
        case Polygon: { // filled, grown outwards by params.x
            constant float2 *corners = points + shape.first;
            float distance = INFINITY;
            bool inside = false;
            for (uint i = 0, j = shape.count - 1; i < shape.count; j = i++) {
                float2 a = corners[i], b = corners[j];
                distance = min(distance, segment_distance(p, a, b));
                if ((a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x) inside = !inside;
            }
            coverage = saturate(0.5 - ((inside ? -distance : distance) - shape.params.x) * scale);
            break;
        }
        case Area: { // between a curve with rising x and the horizontal line y = params.x
            constant float2 *curve = points + shape.first;
            float distance = INFINITY;
            float y = curve[0].y;
            for (uint i = 1; i < shape.count; i++) {
                float2 a = curve[i - 1], b = curve[i];
                distance = min(distance, segment_distance(p, a, b));
                if (p.x >= a.x) y = mix(a.y, b.y, saturate((p.x - a.x) / max(b.x - a.x, 1e-6)));
            }
            float below_curve = saturate(0.5 + (p.y > y ? distance : -distance) * scale);
            float below_line = saturate(0.5 + (p.y - shape.params.x) * scale);
            coverage = abs(below_curve - below_line);
            break;
        }
        case Glyphs: {
            float2 texel = shape.axis.xy + (p - shape.shape.xy) * scale;
            coverage = glyphs.read(uint2(texel)).r;
            break;
        }
    }

    if (shape.params.w > 0.0) coverage *= saturate(0.5 - box_distance(p, shape.clip, shape.params.w) * scale);

    float4 color = float4(shape.colors[0]) / 65535.0;
    switch (shape.paint_kind) {
        case Solid:
            break;
        case Linear: {
            float2 along = shape.axis.zw - shape.axis.xy;
            color = gradient(shape, dot(p - shape.axis.xy, along) / max(dot(along, along), 1e-8));
            color.rgb += dither(in.position.xy) * color.a;
            break;
        }
        case Radial: // center and radii
            color = gradient(shape, length((p - shape.axis.xy) / shape.axis.zw));
            color.rgb += dither(in.position.xy) * color.a;
            break;
        default: { // textures: colors[0].a is the opacity
            float2 half_size = shape.shape.zw * 0.5;
            float2 q = p - shape.shape.xy - half_size;
            float2 turn = float2(cos(shape.params.z), sin(shape.params.z));
            q = float2(q.x * turn.x + q.y * turn.y, q.y * turn.x - q.x * turn.y);
            float2 uv = mix(shape.axis.xy, shape.axis.zw, (q + half_size) / shape.shape.zw);
            float4 sample = shape.paint_kind == Picture    ? pictures.sample(smooth, uv)
                            : shape.paint_kind == Cover    ? cover.sample(smooth, uv)
                            : shape.paint_kind == Backdrop ? backdrop.sample(smooth, uv)
                                                           : float4(video.sample(smooth, uv).rgb, 1.0);
            color = sample * color.a;
        }
    }
    return color * coverage;
}
