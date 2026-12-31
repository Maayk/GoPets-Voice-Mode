"""Geodo em 3D: modelo, poses e render de todos os quadros (Blender + Cycles).

    blender -b --factory-startup -P tools/geodo/geodo.py -- <saida> [--only a,b] [--preview] [--cpu]

Gera <saida>/<animacao>_<quadro>.png (384x416). Depois rode pack.py para montar o atlas.
"""
import bpy, math, os, random, sys
from mathutils import Vector, Euler

TAU = math.tau
argv = sys.argv[sys.argv.index("--") + 1:]
OUT = os.path.abspath(argv[0])
ONLY = set(argv[argv.index("--only") + 1].split(",")) if "--only" in argv else None
PREVIEW = "--preview" in argv
GEODO = True  # False desenha a pedrinha antiga, que usa as mesmas poses
os.makedirs(OUT, exist_ok=True)

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
col = scene.collection


# --------------------------------------------------------------------------- materiais
def srgb(h):
    h = h.lstrip("#")
    c = [int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)]
    return tuple(x / 12.92 if x <= .04045 else ((x + .055) / 1.055) ** 2.4 for x in c) + (1.0,)


def mat(name, color, rough=.55, sss=0.0, emit=0.0, coat=0.0, metal=0.0, alpha=1.0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = srgb(color)
    b.inputs["Roughness"].default_value = rough
    b.inputs["Metallic"].default_value = metal
    b.inputs["Coat Weight"].default_value = coat
    b.inputs["Subsurface Weight"].default_value = sss
    b.inputs["Subsurface Scale"].default_value = .08
    b.inputs["Alpha"].default_value = alpha
    if emit:
        b.inputs["Emission Color"].default_value = srgb(color)
        b.inputs["Emission Strength"].default_value = emit
    return m


def stone():
    m = mat("stone", "#A79A8E", .50, sss=.06, coat=.12)
    nt = m.node_tree
    N, L = nt.nodes, nt.links
    bsdf = N["Principled BSDF"]
    tc = N.new("ShaderNodeTexCoord")
    n1 = N.new("ShaderNodeTexNoise"); n1.inputs["Scale"].default_value = 1.7; n1.inputs["Detail"].default_value = 3
    r1 = N.new("ShaderNodeValToRGB")
    r1.color_ramp.elements[0].position = .32; r1.color_ramp.elements[0].color = srgb("#85786F")
    r1.color_ramp.elements[1].position = .68; r1.color_ramp.elements[1].color = srgb("#C2B4A4")
    # pintinhas de pedra
    v = N.new("ShaderNodeTexVoronoi"); v.inputs["Scale"].default_value = 9
    r2 = N.new("ShaderNodeValToRGB")
    r2.color_ramp.elements[0].position = .10; r2.color_ramp.elements[0].color = (1, 1, 1, 1)
    r2.color_ramp.elements[1].position = .17; r2.color_ramp.elements[1].color = (0, 0, 0, 1)
    mix = N.new("ShaderNodeMix"); mix.data_type = "RGBA"
    mix.inputs[7].default_value = srgb("#5E544F")
    k = N.new("ShaderNodeMath"); k.operation = "MULTIPLY"; k.inputs[1].default_value = .55
    # base mais escura embaixo
    sep = N.new("ShaderNodeSeparateXYZ")
    rz = N.new("ShaderNodeMapRange"); rz.inputs["From Min"].default_value = -.8; rz.inputs["From Max"].default_value = .1
    rz.inputs["To Min"].default_value = .55; rz.inputs["To Max"].default_value = 0
    mix2 = N.new("ShaderNodeMix"); mix2.data_type = "RGBA"; mix2.inputs[7].default_value = srgb("#5F5452")
    n2 = N.new("ShaderNodeTexNoise"); n2.inputs["Scale"].default_value = 11; n2.inputs["Detail"].default_value = 4
    bump = N.new("ShaderNodeBump"); bump.inputs["Strength"].default_value = .16; bump.inputs["Distance"].default_value = .05
    for n in (n1, v, n2):
        L.new(tc.outputs["Object"], n.inputs["Vector"])
    L.new(n1.outputs[0], r1.inputs[0]); L.new(v.outputs["Distance"], r2.inputs[0])
    L.new(r2.outputs[0], k.inputs[0]); L.new(k.outputs[0], mix.inputs[0]); L.new(r1.outputs[0], mix.inputs[6])
    L.new(tc.outputs["Object"], sep.inputs[0]); L.new(sep.outputs["Z"], rz.inputs["Value"])
    L.new(rz.outputs[0], mix2.inputs[0]); L.new(mix.outputs[2], mix2.inputs[6])
    # veio claro de quartzo dando a volta na pedra
    rot = N.new("ShaderNodeVectorRotate"); rot.rotation_type = "EULER_XYZ"; rot.inputs["Rotation"].default_value = (.12, .62, 0)
    nv = N.new("ShaderNodeTexNoise"); nv.inputs["Scale"].default_value = 2.2
    sv = N.new("ShaderNodeSeparateXYZ")
    wob = N.new("ShaderNodeMath"); wob.operation = "MULTIPLY_ADD"; wob.inputs[1].default_value = .26; wob.inputs[2].default_value = .27
    dv = N.new("ShaderNodeMath"); dv.operation = "ADD"
    ab = N.new("ShaderNodeMath"); ab.operation = "ABSOLUTE"
    rv = N.new("ShaderNodeMapRange"); rv.inputs["From Min"].default_value = .035; rv.inputs["From Max"].default_value = .065
    rv.inputs["To Min"].default_value = .85; rv.inputs["To Max"].default_value = 0
    mix3 = N.new("ShaderNodeMix"); mix3.data_type = "RGBA"; mix3.inputs[7].default_value = srgb("#EFE8DC")
    L.new(tc.outputs["Object"], rot.inputs["Vector"]); L.new(rot.outputs[0], sv.inputs[0]); L.new(tc.outputs["Object"], nv.inputs["Vector"])
    L.new(nv.outputs[0], wob.inputs[0]); L.new(wob.outputs[0], dv.inputs[0]); L.new(sv.outputs["Z"], dv.inputs[1])
    L.new(dv.outputs[0], ab.inputs[0]); L.new(ab.outputs[0], rv.inputs["Value"]); L.new(rv.outputs[0], mix3.inputs[0])
    L.new(mix2.outputs[2], mix3.inputs[6]); L.new(mix3.outputs[2], bsdf.inputs["Base Color"])
    L.new(n2.outputs[0], bump.inputs["Height"]); L.new(bump.outputs[0], bsdf.inputs["Normal"])
    return m


def crystal(name, low, high, z0, z1, glow=.22):
    """Gema facetada: cor em degrade, casca polida, pelicula iridescente e luz por dentro."""
    m = mat(name, low, .07, sss=.0, coat=1)
    nt = m.node_tree
    N, L = nt.nodes, nt.links
    b = N["Principled BSDF"]
    b.inputs["IOR"].default_value = 1.75
    b.inputs["Transmission Weight"].default_value = .32
    b.inputs["Coat Roughness"].default_value = .02
    b.inputs["Thin Film Thickness"].default_value = 420
    b.inputs["Thin Film IOR"].default_value = 1.45
    tc = N.new("ShaderNodeTexCoord"); sep = N.new("ShaderNodeSeparateXYZ"); mr = N.new("ShaderNodeMapRange")
    mr.inputs["From Min"].default_value, mr.inputs["From Max"].default_value = z0, z1
    ramp = N.new("ShaderNodeValToRGB")
    ramp.color_ramp.elements[0].color, ramp.color_ramp.elements[1].color = srgb(low), srgb(high)
    # cada faceta pega um tom um pouco diferente
    geo = N.new("ShaderNodeNewGeometry"); vm = N.new("ShaderNodeVectorMath"); vm.operation = "DOT_PRODUCT"
    vm.inputs[1].default_value = (-.35, -.25, .9)
    f = N.new("ShaderNodeMapRange"); f.inputs["From Min"].default_value = -.8; f.inputs["From Max"].default_value = 1
    f.inputs["To Min"].default_value = .45; f.inputs["To Max"].default_value = 1.35
    hsv = N.new("ShaderNodeHueSaturation")
    L.new(tc.outputs["Object"], sep.inputs[0]); L.new(sep.outputs["Z"], mr.inputs["Value"]); L.new(mr.outputs[0], ramp.inputs[0])
    L.new(geo.outputs["True Normal"], vm.inputs[0]); L.new(vm.outputs["Value"], f.inputs["Value"])
    L.new(ramp.outputs[0], hsv.inputs["Color"]); L.new(f.outputs[0], hsv.inputs["Value"])
    L.new(hsv.outputs[0], b.inputs["Base Color"]); L.new(hsv.outputs[0], b.inputs["Emission Color"])
    b.inputs["Emission Strength"].default_value = glow
    return m


M = dict(
    stone=stone(), limb=mat("limb", "#8D8077", .55, sss=.06), foot=mat("foot", "#6C605B", .6),
    moss=mat("moss", "#6FA843", .85, sss=.15), moss2=mat("moss2", "#93C558", .85, sss=.15),
    leaf=mat("leaf", "#6CC24A", .4, sss=.25), stem=mat("stem", "#55993A", .5),
    petal=mat("petal", "#FF8FB8", .45, sss=.3), core=mat("core", "#FFD24A", .5),
    white=mat("white", "#FFFFFF", .18, coat=.6), iris=mat("iris", "#2A1710", .12, coat=1),
    iris2=mat("iris2", "#8A5230", .2, coat=.8), shine=mat("shine", "#FFFFFF", .2, emit=1.4),
    line=mat("line", "#3A2016", .55), mouth=mat("mouth", "#7A2B2B", .5), tongue=mat("tongue", "#FF7D86", .45),
    blush=mat("blush", "#F58B7C", .7, alpha=.62), tear=mat("tear", "#6FC6FF", .08, coat=1, emit=.25),
    dark=mat("dark", "#363D5C", .35, coat=.3), glow=mat("glow", "#7DF3CB", .3, emit=1.5),
    grey=mat("grey", "#C9CFDE", .35, metal=.3), cream=mat("cream", "#FFF6E3", .5), red=mat("red", "#E4544B", .4, coat=.3),
    coffee=mat("coffee", "#5A3320", .25), steam=mat("steam", "#FFFFFF", .8, alpha=.6, emit=.4),
    yellow=mat("yellow", "#FFC93C", .35, emit=.25), bulb=mat("bulb", "#FFE27A", .15, emit=1.3),
    blue=mat("blue", "#4F9DF0", .4), wood=mat("wood", "#C48A4F", .5), glass=mat("glass", "#CFEFFF", .05, alpha=.2, coat=1),
    potion=mat("potion", "#6FE39B", .2, emit=.35), purple=mat("purple", "#8E7BEA", .4, coat=.2),
    heart=mat("heart", "#FF5F86", .25, coat=.6, emit=.2),
    gem=crystal("gem", "#7C6BFF", "#F0A6FF", -.55, .85), spike=crystal("spike", "#8F7BFF", "#7DF0F2", 0, .55, .35),
    gemlimb=crystal("gemlimb", "#59D6E6", "#8F7BFF", 0, .9, .3), shell=mat("shell", "#5A5470", .8), rim=mat("rim", "#F4E3C0", .35, coat=.4),
)
if GEODO:
    M["foot"] = M["shell"]
    M["iris2"] = mat("iris2g", "#8B6BFF", .2, coat=.8, emit=.35)
    M["iris"] = mat("irisg", "#1E1636", .12, coat=1)
    M["line"] = mat("lineg", "#2C2148", .5)


# --------------------------------------------------------------------------- geometria
def add(name, data, m=None, parent=None, loc=(0, 0, 0), rot=(0, 0, 0), scale=(1, 1, 1)):
    o = bpy.data.objects.new(name, data)
    col.objects.link(o)
    o.parent = parent
    o.location, o.rotation_euler, o.scale = loc, rot, scale
    if m and data:
        data.materials.append(M[m])
    return o


def empty(name, parent=None, loc=(0, 0, 0), rot=(0, 0, 0)):
    return add(name, None, None, parent, loc, rot)


def smooth(me):
    me.polygons.foreach_set("use_smooth", [True] * len(me.polygons))
    return me


def from_op(op, **kw):
    op(**kw)
    o = bpy.context.object
    me = o.data
    bpy.data.objects.remove(o)
    return me


def ball(name, m, parent, loc, r, segs=32):
    r = (r, r, r) if isinstance(r, (int, float)) else r
    me = smooth(from_op(bpy.ops.mesh.primitive_uv_sphere_add, segments=segs, ring_count=segs // 2))
    return add(name, me, m, parent, loc, scale=r)


def box(name, m, parent, loc, size, bevel=.03, rot=(0, 0, 0)):
    me = from_op(bpy.ops.mesh.primitive_cube_add, size=1)
    me.transform(__import__("mathutils").Matrix.Diagonal((*size, 1)))
    o = add(name, me, m, parent, loc, rot)
    b = o.modifiers.new("b", "BEVEL"); b.width = bevel; b.segments = 4
    smooth(me)
    return o


def cyl(name, m, parent, loc, r, h, rot=(0, 0, 0), r2=None, bevel=.015):
    me = from_op(bpy.ops.mesh.primitive_cone_add, vertices=40, radius1=r, radius2=r if r2 is None else r2, depth=h)
    o = add(name, me, m, parent, loc, rot)
    b = o.modifiers.new("b", "BEVEL"); b.width = bevel; b.segments = 3; b.limit_method = "ANGLE"
    smooth(me)
    return o


def torus(name, m, parent, loc, R, r, rot=(0, 0, 0)):
    me = smooth(from_op(bpy.ops.mesh.primitive_torus_add, major_radius=R, minor_radius=r, major_segments=40))
    return add(name, me, m, parent, loc, rot)


def tube(name, m, parent, pts, r, loc=(0, 0, 0), cyclic=False, fill=False):
    cu = bpy.data.curves.new(name, "CURVE")
    cu.dimensions = "2D" if fill else "3D"
    cu.resolution_u = 14
    sp = cu.splines.new("BEZIER")
    sp.bezier_points.add(len(pts) - 1)
    for bp, p in zip(sp.bezier_points, pts):
        bp.co = p
        bp.handle_left_type = bp.handle_right_type = "AUTO"
    sp.use_cyclic_u = cyclic
    cu.bevel_depth = r
    cu.bevel_resolution = 5
    cu.use_fill_caps = True
    return add(name, cu, m, parent, loc)


def text(name, s, m, parent, size=.4):
    cu = bpy.data.curves.new(name, "FONT")
    cu.body = s
    cu.size = size
    cu.align_x, cu.align_y = "CENTER", "CENTER"
    cu.extrude, cu.bevel_depth, cu.bevel_resolution = .03, .022, 3
    cu.offset = .012
    return add(name, cu, m, parent, rot=(math.pi / 2, 0, 0))


A, B, C = (.90, .78, .94) if GEODO else (1.0, .84, .80)


def body_point(u):
    """Vetor unitario -> superficie do seixo (mais largo embaixo, base assentada)."""
    w = 1 - .10 * u.z - .05 * u.z * u.z
    z = C * u.z
    if z < -.52:
        z = -.52 + (z + .52) * .55
    p = Vector((A * u.x * w, B * u.y * w, z))
    # leve assimetria de pedra rolada de rio
    p.x += .035 * math.sin(2.3 * u.z + .6) + .02 * math.sin(3.1 * u.y + 1)
    p.z += .03 * math.sin(2.2 * u.x + .5) * (.5 + .5 * u.z)
    return p


def face(az, el):
    ca = math.cos(el)
    return body_point(Vector((math.sin(az) * ca, -math.cos(az) * ca, math.sin(el))))


root = empty("root")
hip = empty("hip", root)
body = empty("body", hip)
if GEODO:
    me = from_op(bpy.ops.mesh.primitive_ico_sphere_add, subdivisions=3)
    grnd = random.Random(5)
    for vert in me.vertices:
        u = (vert.co.normalized() + Vector([grnd.uniform(-.07, .07) for _ in range(3)])).normalized()
        front = max(0, -u.y - .55) * (1 if abs(u.z) < .6 else 0)
        vert.co = body_point(u) * (1 + (0 if front else grnd.uniform(-.045, .05)))
    add("rock", me, "gem", body)
else:
    me = smooth(from_op(bpy.ops.mesh.primitive_uv_sphere_add, segments=96, ring_count=64))
    for vert in me.vertices:
        vert.co = body_point(vert.co.normalized())
    add("rock", me, "stone", body)


def shard(parent, loc, direction, length, r, m="spike", sides=6):
    """Cristal prismatico com ponta."""
    verts = []
    for z, k in ((-.08, .75), (0, .85), (length * .62, 1.0)):
        for i in range(sides):
            a = TAU * (i + .5) / sides
            verts.append((k * r * math.cos(a), k * r * math.sin(a), z))
    verts.append((r * .12, 0, length))
    fs = [tuple(reversed(range(sides)))]
    for j in range(2):
        for i in range(sides):
            n = (i + 1) % sides
            fs.append((j * sides + i, j * sides + n, (j + 1) * sides + n, (j + 1) * sides + i))
    fs += [(2 * sides + i, 2 * sides + (i + 1) % sides, 3 * sides) for i in range(sides)]
    sm = bpy.data.meshes.new("shard")
    sm.from_pydata(verts, [], fs)
    o = add("shard", sm, m, parent, loc, Vector(direction).to_track_quat("Z", "Y").to_euler())
    b = o.modifiers.new("b", "BEVEL"); b.width = .012; b.segments = 1
    return o

if GEODO:
    # casca de pedra com borda dourada, quebrada como um geodo
    def edge(a):
        return -.40 + .055 * math.sin(5 * a + 1) + .045 * math.sin(9 * a) + .03 * math.sin(14 * a + 2)
    n, m_ = 96, 14
    verts, fs, rimpts = [], [], []
    srnd = random.Random(2)
    for i in range(n):
        a = TAU * i / n
        top = max(-.95, min(.0, edge(a)))
        for j in range(m_):
            e = -math.pi / 2 + (math.asin(top) + math.pi / 2) * j / (m_ - 1)
            verts.append(face(a, e) * (1.055 + (srnd.uniform(-.012, .012) if 0 < j < m_ - 1 else 0)))
        rimpts.append(face(a, math.asin(top)) * 1.05)
    for i in range(n):
        for j in range(m_ - 1):
            k = (i + 1) % n
            fs.append((i * m_ + j, k * m_ + j, k * m_ + j + 1, i * m_ + j + 1))
    sh = bpy.data.meshes.new("shell")
    sh.from_pydata(verts, [], fs)
    add("shell", smooth(sh), "shell", body)
    tube("rim", "rim", body, rimpts, .034, cyclic=True)
    for az, el, ln, r in ((2.1, .55, .42, .13), (-2.1, .50, .46, .13), (1.75, .15, .30, .10), (-1.75, .12, .32, .10), (2.7, .8, .40, .13), (-2.7, .8, .40, .13)):
        q = face(az, el)
        shard(body, q * .93, q, ln, r)

# touceira de musgo
rnd = random.Random(7)
for i in range(0 if GEODO else 150):
    a = rnd.random() * TAU
    e = math.radians(90 - 40 * math.sqrt(rnd.random()) * (1 + .3 * math.sin(3 * a + 1)))
    p = face(a, e)
    r = rnd.uniform(.045, .085)
    ball("mossball", "moss2" if rnd.random() < .4 else "moss", body, p, (r, r, r * .8), 12)
for az, el, n in () if GEODO else ((1.05, .55, 9), (-1.2, .15, 7)):
    for i in range(n):
        ball("mossball", "moss2" if i % 3 == 0 else "moss", body,
             face(az + rnd.uniform(-.16, .16), el + rnd.uniform(-.12, .12)), rnd.uniform(.035, .06), 12)

moss = [o for o in body.children if o.name.startswith("mossball")]
if moss:
  with bpy.context.temp_override(active_object=moss[0], selected_objects=moss, selected_editable_objects=moss):
    bpy.ops.object.join()

# broto com flor
sprout = empty("sprout", body, face(0, math.pi / 2 - .02) - Vector((0, 0, .02)))
tube("stem", "stem", sprout, [(0, 0, 0), (.03, 0, .16), (0, 0, .33)], .032)


def leaf(side):
    e = empty("leafpivot", sprout, (.02, 0, .15))
    n, verts, faces = 14, [], []
    for i in range(n + 1):
        t = i / n
        w = .125 * math.sin(math.pi * t ** .8) ** .9
        for j in range(5):
            v = (j - 2) / 2
            verts.append((side * t * .42, v * w * .9, .16 * math.sin(t * 2.2) + .05 * abs(v) + .5 * v * w * .8))
    for i in range(n):
        for j in range(4):
            q = i * 5 + j
            faces.append((q, q + 1, q + 6, q + 5))
    lm = bpy.data.meshes.new("leaf")
    lm.from_pydata(verts, [], faces)
    o = add("leaf", smooth(lm), "leaf", e)
    s = o.modifiers.new("s", "SOLIDIFY"); s.thickness = .022
    return e


leafL, leafR = leaf(-1), leaf(1)
if GEODO:
    # coroa de cristais no lugar do broto: duas "orelhas" e uma ponta central
    for o in [c for c in sprout.children_recursive]:
        bpy.data.objects.remove(o)
    leafL, leafR = empty("earL", sprout, (-.36, 0, -.14)), empty("earR", sprout, (.36, 0, -.14))
    shard(leafL, (0, 0, 0), (-.42, 0, 1), .66, .165)
    shard(leafR, (0, 0, 0), (.42, 0, 1), .66, .165)
    shard(sprout, (0, .02, -.05), (.03, 0, 1), .46, .14)
    shard(sprout, (-.17, -.10, -.08), (-.25, -.25, 1), .26, .085)
    shard(sprout, (.19, -.08, -.08), (.3, -.2, 1), .22, .08)
flower = empty("flower", sprout, (0, -.02, .36), (.35, 0, 0))
for i in range(0 if GEODO else 5):
    a = TAU * i / 5 + math.pi / 2
    ball("petal", "petal", flower, (.105 * math.cos(a), 0, .105 * math.sin(a)), (.085, .04, .085), 24)
GEODO or ball("core", "core", flower, (0, -.035, 0), (.06, .04, .06), 24)

# rosto: cada peca olha para fora da superficie
FACE = []


def feature(az, el, off=0.0):
    e = empty("feat", body)
    e["az"], e["el"], e["off"] = az, el, off
    FACE.append(e)
    return e


EYE_AZ, EYE_EL = .36, .16
eyes = []
for s in (-1, 1):
    f = feature(s * EYE_AZ, EYE_EL)
    opened = empty("open", f)
    ball("rim", "line", opened, (0, .012, 0), (.218, .05, .243))
    ball("sclera", "white", opened, (0, 0, 0), (.197, .06, .222))
    pupil = empty("pupil", opened)
    ball("iris", "iris", pupil, (0, -.034, 0), (.152, .042, .172))
    ball("iris2", "iris2", pupil, (0, -.052, -.062), (.095, .026, .075))
    ball("pup", "iris", pupil, (0, -.058, -.012), (.082, .026, .09))
    ball("sh1", "shine", pupil, (-.05, -.076, .068), (.05, .014, .056), 20)
    ball("sh2", "shine", pupil, (.055, -.078, -.06), (.024, .01, .026), 16)
    happy = tube("happy", "line", f, [(-.15, -.03, -.04), (0, -.04, .10), (.15, -.03, -.04)], .032)
    shut = tube("shut", "line", f, [(-.15, -.03, .03), (0, -.04, -.06), (.15, -.03, .03)], .030)
    brow = tube("brow", "line", feature(s * (EYE_AZ + .01), EYE_EL + .40),
                [(-.11, -.02, 0), (0, -.03, .025), (.11, -.02, 0)], .026)
    eyes.append(dict(f=f, opened=opened, pupil=pupil, happy=happy, shut=shut, brow=brow, s=s))
    bl = feature(s * .66, -.10)
    ball("blush", "blush", bl, (0, -.004, 0), (.125, .022, .075))

mf = feature(0, -.10)
mouths = {
    "smile": [tube("m", "line", mf, [(-.085, -.02, .03), (-.045, -.02, -.02), (0, -.025, .005), (.045, -.02, -.02), (.085, -.02, .03)], .021)],
    "flat": [tube("m", "line", mf, [(-.07, -.02, 0), (0, -.025, 0), (.07, -.02, 0)], .021)],
    "sad": [tube("m", "line", mf, [(-.09, -.02, -.05), (0, -.025, .02), (.09, -.02, -.05)], .022)],
    "wavy": [tube("m", "line", mf, [(-.12, -.02, -.01), (-.06, -.02, .025), (0, -.02, -.02), (.06, -.02, .025), (.12, -.02, -.01)], .02)],
    "o": [ball("m", "line", mf, (0, 0, -.02), (.062, .03, .075)), ball("m", "mouth", mf, (0, -.014, -.02), (.044, .028, .056))],
}


def open_mouth():
    n = 24
    pts = [(-.135, 0, .035)] + [(.135 * -math.cos(math.pi * i / n), 0, .035 - .17 * math.sin(math.pi * i / n)) for i in range(1, n)] + [(.135, 0, .035)]
    objs = []
    for mname, k, y in (("line", 1.17, -.002), ("mouth", 1.0, -.03)):
        verts = [(x * k, y, .035 + (z - .035) * k + (.012 if k > 1 else 0)) for x, _, z in pts]
        m2 = bpy.data.meshes.new("open")
        m2.from_pydata(verts, [], [tuple(range(len(verts)))])
        o = add("m", m2, mname, mf)
        so = o.modifiers.new("s", "SOLIDIFY"); so.thickness = .03
        be = o.modifiers.new("b", "BEVEL"); be.width = .012; be.segments = 3
        objs.append(o)
    objs.append(ball("m", "tongue", mf, (0, -.043, -.075), (.075, .02, .042)))
    return objs


mouths["open"] = open_mouth()

# bracos e pes
def gemball(name, r):
    if not GEODO:
        return ball(name, "limb", hip, (0, 0, 0), r)
    return add(name, from_op(bpy.ops.mesh.primitive_ico_sphere_add, subdivisions=1), "gemlimb", hip, scale=(r * 1.12,) * 3)


arms = []
for s in (-1, 1):
    arms.append(dict(s=s, curve=tube("arm", "gemlimb" if GEODO else "limb", hip, [(0, 0, 0)] * 3, .092),
                     hand=gemball("hand", .13), cap=gemball("cap", .1)))
if GEODO:
    for a in arms:
        a["curve"].data.bevel_resolution = 1
feet = [ball("foot", "foot", root, (0, 0, 0), (.21, .25, .12)) for _ in (0, 1)]

# --------------------------------------------------------------------------- aderecos
P = {}


def prop(name, parent=None):
    e = empty("prop_" + name, parent or hip)
    P[name] = e
    return e


lap = prop("laptop")
box("base", "grey", lap, (0, 0, 0), (.92, .5, .05), .02)
scr = empty("scr", lap, (0, -.27, .03), (.22, 0, 0))
box("lid", "dark", scr, (0, 0, .20), (.92, .045, .42), .035)
logo = ball("logo", "glow", scr, (0, -.03, .20), (.07, .012, .06))

# mini editor com linhas de codigo que vao sendo digitadas
edt = prop("editor", root)
box("win", "dark", edt, (0, .03, 0), (.66, .05, .56), .05)
for i, c in enumerate(("red", "yellow", "potion")):
    ball("tl", c, edt, (-.26 + .075 * i, -.01, .215), (.024, .012, .024), 12)
code = []
for row, segs in enumerate(((("purple", 0, .16), ("cream", .19, .22)), (("blue", .07, .20), ("yellow", .30, .13)),
                            (("potion", .07, .30),), (("purple", 0, .10), ("petal", .13, .26)))):
    for c, x0, wd in segs:
        code.append((row, x0, wd, box("ln", c, edt, (0, 0, .12 - .105 * row), (1, .02, .045), .008)))

book = prop("book")
for s in (-1, 1):
    box("cover", "blue", book, (s * .235, 0, 0), (.47, .035, .56), .02, (0, 0, s * .28))
    box("pages", "cream", book, (s * .225, .04, .01), (.42, .05, .50), .015, (0, 0, s * .28))
ball("bookmark", "yellow", book, (.23, -.085, .02), (.075, .012, .075))
page = empty("page", book, (0, .06, .01))
box("pg", "cream", page, (.21, 0, 0), (.42, .012, .49), .005)

mug = prop("mug")
cyl("cup", "white", mug, (0, 0, 0), .165, .30, r2=.18, bevel=.03)
cyl("cof", "coffee", mug, (0, 0, .145), .15, .02)
torus("ear", "white", mug, (.2, 0, 0), .085, .03, (math.pi / 2, 0, 0))
hh = ball("mh", "heart", mug, (0, -.17, 0), (.05, .015, .05))
steam = [ball("st", "steam", mug, (0, 0, .3), .05, 16) for _ in range(4)]

mag = prop("magnifier")
torus("ring", "yellow", mag, (0, 0, .2), .20, .035, (math.pi / 2, 0, 0))
cyl("lens", "glass", mag, (0, 0, .2), .19, .02, (math.pi / 2, 0, 0))
cyl("handle", "wood", mag, (0, 0, -.13), .042, .28)

flask = prop("flask")
cyl("fl", "glass", flask, (0, 0, .0), .23, .34, r2=.075, bevel=.05)
cyl("nk", "glass", flask, (0, 0, .24), .072, .18)
torus("lip", "white", flask, (0, 0, .33), .078, .018)
cyl("liq", "potion", flask, (0, 0, -.055), .20, .20, r2=.125, bevel=.03)
bubbles = [ball("bb", "potion", flask, (0, 0, .4), .05, 16) for _ in range(5)]

ham = prop("hammer")
cyl("hh", "wood", ham, (0, 0, .15), .04, .5)
box("head", "grey", ham, (0, 0, .42), (.36, .17, .17), .035)
helmet = prop("helmet", body)
ball("dome", "yellow", helmet, (0, 0, 0), (.62, .56, .36))
cyl("brim", "yellow", helmet, (0, -.10, -.02), .70, .05, bevel=.02)
box("ridge", "yellow", helmet, (0, 0, .12), (.13, .98, .52), .06)
block = prop("block", root)
box("anvil", "purple", block, (0, 0, 0), (.42, .34, .24), .05)
sparks = [ball("sp", "yellow", block, (0, 0, .2), .035, 12) for _ in range(5)]

phones = prop("phones", body)
torusband = tube("band", "dark", phones, [(-1.0, 0, .02), (-.72, 0, .62), (0, 0, .87), (.72, 0, .62), (1.0, 0, .02)], .05)
for s in (-1, 1):
    ball("cupo", "purple", phones, (s * 1.0, -.02, -.02), (.13, .22, .24))
    ball("cupi", "dark", phones, (s * .93, -.02, -.02), (.11, .24, .26))

bulb = prop("bulb", root)
ball("b", "bulb", bulb, (0, 0, .06), (.17, .17, .18))
cyl("bs", "grey", bulb, (0, 0, -.13), .08, .11)
rays = [tube("ray", "yellow", bulb, [(.25 * math.cos(a), 0, .06 + .25 * math.sin(a)), (.34 * math.cos(a), 0, .06 + .34 * math.sin(a))], .022)
        for a in (math.radians(d) for d in (0, 45, 90, 135, 180))]


def heart_mesh():
    pts = []
    for i in range(48):
        t = TAU * i / 48
        pts.append((.016 * 16 * math.sin(t) ** 3 / 1.6, 0, (13 * math.cos(t) - 5 * math.cos(2 * t) - 2 * math.cos(3 * t) - math.cos(4 * t)) / 100))
    m2 = bpy.data.meshes.new("heart")
    m2.from_pydata(pts, [], [tuple(range(48))])
    return m2


hearts = []
for i in range(4):
    e = prop(f"heart{i}", root)
    o = add("heart", heart_mesh(), "heart", e)
    so = o.modifiers.new("s", "SOLIDIFY"); so.thickness = .09; so.offset = 0
    be = o.modifiers.new("b", "BEVEL"); be.width = .035; be.segments = 4
    hearts.append(e)

zs = [text(f"z{i}", "Z", "blue", prop(f"zz{i}", root), .3) for i in range(3)]
text("ex", "!", "red", prop("bang", root), .72)
text("qu", "?", "yellow", prop("quest", root), .55)
text("n1", "♪", "purple", prop("note0", root), .45)
text("n2", "♫", "blue", prop("note1", root), .45)
dots = [ball("dot", "white", prop(f"dot{i}", root), (0, 0, 0), (.05 + .03 * i,) * 3, 20) for i in range(3)]
tears = [ball("tear", "tear", prop(f"tear{i}", body), (0, 0, 0), (.045, .03, .06), 20) for i in range(2)]
confetti = []
crnd = random.Random(3)
for i in range(22):
    e = prop(f"conf{i}", root)
    box("c", ("red", "yellow", "blue", "potion", "purple", "petal")[i % 6], e, (0, 0, 0), (.13, .02, .085), .006)
    confetti.append((e, crnd.uniform(-1.2, 1.2), crnd.uniform(-.5, .3), crnd.random(), crnd.uniform(.7, 1.2)))


# --------------------------------------------------------------------------- pose
def show(o, on):
    o.hide_render = not on
    for c in o.children:
        show(c, on)


BASE = dict(x=0, z=0, sq=0, lean=0, yaw=0, pitch=0, gx=0, gy=0, blink=0, eyes="open", mouth="smile", brow=None,
            hl=(-1.02, -.25, .60), hr=(1.02, -.25, .60), fl=(0, 0), fr=(0, 0), sway=0, wide=1, props={}, roll=0)


def pose(**kw):
    p = dict(BASE); p.update(kw)
    sq = p["sq"]
    root.location = (p["x"], 0, p["z"])
    hip.location = (0, 0, .10)
    hip.scale = (1 + sq * .55, 1 + sq * .55, 1 - sq)
    hip.rotation_euler = (0, p["lean"], 0)
    body.location = (0, 0, .73 if GEODO else .66)
    body.rotation_euler = Euler((-p["pitch"], p["roll"], p["yaw"]))
    flex = .22 if GEODO else 1
    sprout.rotation_euler = (-.05, p["sway"] * flex, 0)
    leafL.rotation_euler = (0, p["sway"] * .9 * flex, 0 if GEODO else .25)
    leafR.rotation_euler = (0, p["sway"] * .9 * flex, 0 if GEODO else -.25)
    for f in FACE:
        az, el = f["az"] + p["gx"] * .10, f["el"] + p["gy"] * .07
        f.location = face(az, el)
        f.rotation_euler = Euler((-el * .75, 0, az * .95))
    for e in eyes:
        kind = p["eyes"]
        op = kind == "open" and p["blink"] < .85
        show(e["opened"], op)
        show(e["happy"], kind == "happy")
        show(e["shut"], kind == "shut" or (kind == "open" and not op))
        w = p["wide"]
        e["opened"].scale = (w, 1, w * (1 - p["blink"]))
        e["pupil"].location = (p["gx"] * .042, 0, p["gy"] * .045)
        b = p["brow"]
        show(e["brow"], b is not None)
        if b is not None:
            e["brow"].rotation_euler = (0, -e["s"] * b, 0)
    for k, objs in mouths.items():
        for o in objs:
            show(o, k == p["mouth"])
    for a, key in zip(arms, ("hl", "hr")):
        h = Vector(p[key])
        sh = Vector((a["s"] * (.74 if GEODO else .83), -.18, .62 if GEODO else .58))
        mid = (sh + h) / 2
        d = h - sh
        bend = max(0, .62 - d.length) * .45
        mid += Vector((a["s"] * bend, -.05, -bend * .5))
        for bp, q in zip(a["curve"].data.splines[0].bezier_points, (sh, mid, h)):
            bp.co = q
        a["hand"].location = h
        a["cap"].location = sh
    for f, (dx, dz), s in zip(feet, (p["fl"], p["fr"]), (-1, 1)):
        f.location = (s * .40 + dx, -.22, .11 + dz)
        f.rotation_euler = (0, 0, 0)
    for name, e in P.items():
        v = p["props"].get(name)
        show(e, v is not None and v.get("s", 1) > .01)
        if v is not None:
            e.location = v.get("p", (0, 0, 0))
            e.rotation_euler = v.get("r", (0, 0, 0))
            sc = v.get("s", 1)
            if GEODO and name == "phones":
                sc, e.location.z = .90, .13
            if GEODO and name == "helmet":
                sc, e.location.z = .88, .72
            e.scale = (sc, sc, sc)


def S(t, k=1, ph=0):
    return math.sin(TAU * (t * k + ph))


def bump(t, c, w):
    """pulso suave ciclico centrado em c"""
    d = abs((t - c + .5) % 1 - .5) / w
    return math.cos(d * math.pi / 2) ** 2 if d < 1 else 0


def breathe(t):
    return dict(sq=.018 * S(t), sway=.09 * S(t, 1, .15), hl=(-1.02, -.25, .60 - .02 * S(t)), hr=(1.02, -.25, .60 - .02 * S(t)))


def a_idle(t):
    return pose(**{**breathe(t), "lean": .02 * S(t, 1, .2), "blink": bump(t, .72, .09)})


def a_gaze(t, d):
    ang = TAU * d / 8
    gx, gy = math.sin(ang), math.cos(ang)
    return pose(**{**breathe(t), "yaw": .30 * gx, "pitch": .13 * gy, "gx": gx, "gy": gy, "blink": bump(t, .72, .09) if d != 4 else 0})


def a_run(t, s):
    hop = abs(S(t))
    st = S(t)
    return pose(z=.10 * hop, sq=.05 * (1 - hop) - .02, lean=s * (.10 + .03 * S(t, 2)), yaw=s * .55, gx=s * .6, sway=-s * .28 + .1 * S(t, 2),
                fl=(.17 * st, .10 * max(0, S(t, 1, .25))), fr=(-.17 * st, .10 * max(0, S(t, 1, .75))), mouth="open",
                hl=(-.98, -.35 - .2 * st, .62 + .18 * st), hr=(.98, -.35 + .2 * st, .62 - .18 * st))


def a_wave(t):
    w = S(t, 2)
    return pose(sq=.02 * S(t, 2), lean=-.05, eyes="happy", mouth="open", sway=.16 * S(t, 2, .2),
                hr=(1.10 + .13 * w, -.30, 1.22 - .03 * abs(w)), hl=(-1.0, -.28, .56))


def confs(t):
    r = {}
    for e, x, y, ph, sp in confetti:
        k = (t + ph) % 1
        r[e.name[5:].split(".")[0]] = dict(p=(x * (.9 + .15 * k), y - .5, 2.55 - 2.2 * k), r=(6 * k * sp, 5 * k + ph * 6, 4 * k), s=min(1, 6 * k, 6 * (1 - k)))
    return r


def a_jump(t, party=False):
    if t < .18:
        z, sq = 0, .16 * math.sin(math.pi * t / .18)
    elif t < .72:
        u = (t - .18) / .54
        z, sq = .34 * 4 * u * (1 - u), -.06 * math.sin(math.pi * u)
    else:
        z, sq = 0, .12 * math.sin(math.pi * (t - .72) / .28) * (1 - (t - .72) / .5)
    up = min(1, z * 4)
    return pose(z=z, sq=sq, eyes="happy", mouth="open", sway=.2 * S(t), lean=.05 * S(t) if party else 0,
                hl=(-1.08, -.3, .62 + .62 * up), hr=(1.08, -.3, .62 + .62 * up),
                fl=(-.03 * up, -.02 * up), fr=(.03 * up, -.02 * up), props=confs(t) if party else {})


def a_fail(t):
    tr = {}
    for i, s in enumerate((-1, 1)):
        k = (t * 2 + i * .5) % 1
        q = face(s * (.40 + .06 * k), .02 - .34 * k)
        tr[f"tear{i}"] = dict(p=(q.x, q.y - .05, q.z), s=min(1, 4 * k, 5 * (1 - k)))
    return pose(sq=.05 + .015 * S(t, 2), pitch=-.12, gy=-.8, eyes="open", blink=.18 + .5 * bump(t, .5, .12), brow=-.38, mouth="sad", sway=.42 + .03 * S(t),
                hl=(-.92, -.42, .40), hr=(.92, -.42, .40), props=tr)


def a_wait(t):
    h = abs(S(t))
    return pose(z=.09 * h, sq=.05 * (1 - h), wide=1.07, mouth="o", brow=-.12, sway=.14 * S(t, 2), hr=(1.02 + .06 * S(t, 2), -.3, 1.34), hl=(-1.0, -.3, .60),
                props={"bang": dict(p=(-.98, -.4, 1.95 + .05 * S(t, 2)), r=(0, .16 * S(t, 2), 0), s=1 + .12 * h)})


def a_type(t, happy=False, phones_on=False):
    l, r = max(0, S(t, 3)), max(0, S(t, 3, .5))
    pr = {"laptop": dict(p=(0, -1.0, .10))}
    if not phones_on:
        pr["editor"] = dict(p=(1.07, -.4, 1.93 + .02 * S(t)), r=(0, .04 * S(t), 0), s=.86)
        typed = min(1, t / .78) * 4 * .43
        for row, x0, wd, o in code:
            k = max(.001, min(1, (typed - row * .43 - x0) / wd)) if t < .93 else max(.001, (1 - t) / .07)
            o.scale = (wd * k, 1, 1)
            o.location.x = -.265 + x0 + wd * k / 2
    if phones_on:
        pr["phones"] = dict(p=(0, 0, .03))
        k = S(t, 2)
        for i in (0, 1):
            u = (t + i * .5) % 1
            pr[f"note{i}"] = dict(p=((-1, 1)[i] * (1.02 + .08 * S(u)), -.4, 1.45 + .75 * u), r=(0, .3 * S(u), 0), s=min(1, 4 * u, 4 * (1 - u)))
        return pose(sq=.03 * k, roll=.07 * S(t), eyes="shut" if t < .5 else "open", gy=-.6, mouth="smile", sway=.2 * S(t),
                    hl=(-.40, -.92, .30 + .10 * l), hr=(.40, -.92, .30 + .10 * r), props=pr)
    return pose(sq=.02 + .012 * S(t, 3), pitch=-.10, gx=.6 * S(t), gy=-.75, blink=bump(t, .9, .08), brow=None if happy else .16,
                eyes="open", mouth="smile" if happy else "flat", sway=.07 * S(t, 3), hl=(-.40, -.92, .30 + .10 * l), hr=(.40, -.92, .30 + .10 * r), props=pr)


def a_read(t):
    sweep = (t * 2) % 1
    page.rotation_euler = (0, 0, -.25 + 0)
    turn = max(0, min(1, (t - .86) / .13))
    page.rotation_euler = (0, 0, .28 + (math.pi - .56) * turn)
    return pose(sq=.015 * S(t), pitch=-.12, gx=-.9 + 1.8 * sweep, gy=-.85, blink=bump(t, .48, .06), mouth="smile", sway=.07 * S(t),
                hl=(-.44, -.95, .32), hr=(.44, -.95, .32 + .08 * math.sin(math.pi * turn)), props={"book": dict(p=(0, -1.0, .31 + .01 * S(t)), r=(-.32, 0, 0), s=.82)})


def a_search(t):
    mx = .62 * S(t)
    return pose(sq=.02 * S(t, 2), yaw=.25 * S(t), lean=.05 * S(t), gx=S(t), gy=-.35, mouth="o", brow=.05, wide=1.03, sway=-.12 * S(t),
                hr=(.62 + mx * .5, -.95, .50), hl=(-1.0, -.3, .55), props={"magnifier": dict(p=(.56 + mx * .5, -1.12, .72 + .05 * S(t, 2)), r=(0, -.2, 0))})


def a_test(t):
    b = {"flask": dict(p=(.0 + .05 * S(t, 2), -1.05, .38), r=(0, .20 * S(t, 2), 0))}
    for i, o in enumerate(bubbles):
        k = (t * 1 + i / 5) % 1
        o.location = (.10 * S(k, 1, i * .37), 0, .36 + .62 * k)
        r = .055 * min(1, 5 * k, 3 * (1 - k)) * (1 + .2 * (i % 2)) + .001
        o.scale = (r, r, r)
    return pose(sq=.015 * S(t, 2), pitch=-.06, gx=.3 * S(t, 2), gy=-.65, blink=bump(t, .3, .06), mouth="smile", brow=-.08, sway=.1 * S(t, 2, .1),
                hl=(-.27 + .05 * S(t, 2), -.98, .33), hr=(.27 + .05 * S(t, 2), -.98, .33), props=b)


def a_build(t):
    k = (t * 2) % 1
    up = math.sin(math.pi * min(1, k / .7) * .5) if k < .7 else max(0, 1 - ((k - .7) / .12)) if k < .82 else 0
    hit = max(0, 1 - (k - .82) / .18) if k >= .82 else 0
    ang = 1.05 - 1.35 * up
    hx, hz = .72 + .12 * up, .60 + .50 * up
    for i, o in enumerate(sparks):
        a = math.radians(30 + 30 * i)
        d = .12 + .55 * (1 - hit)
        o.location = (d * math.cos(a), -.1, .15 + d * math.sin(a))
        r = .04 * hit + .0005
        o.scale = (r, r, r)
    return pose(sq=.05 * hit, lean=.03 * hit, eyes="open", gx=.6, gy=-.6, brow=.2, mouth="flat" if hit < .3 else "open", hl=(-.98, -.35, .55), hr=(hx, -.85, hz),
                sway=.12 * hit, props={"helmet": dict(p=(0, .02, .60), r=(.12, 0, 0)), "hammer": dict(p=(hx, -.92, hz), r=(0, ang, 0), s=.9), "block": dict(p=(.99, -.98, .14))})


def a_think(t):
    pr = {}
    for i in range(3):
        k = max(0, min(1, (t - .10 - .13 * i) * 8)) * max(0, min(1, (.92 - t) * 8))
        pr[f"dot{i}"] = dict(p=(.72 + .15 * i, -.3, 1.62 + .17 * i), s=k)
    k = max(0, min(1, (t - .48) * 7)) * max(0, min(1, (.92 - t) * 8))
    pr["quest"] = dict(p=(1.08, -.3, 2.20 + .02 * S(t, 2)), r=(0, .12 * S(t, 2), 0), s=k)
    return pose(sq=.018 * S(t), lean=.04 * S(t), yaw=.14, gx=.8 * math.cos(TAU * t * .5) ** 2, gy=.8, blink=bump(t, .3, .05), mouth="flat", brow=-.16,
                hr=(.30, -.98, .50 + .015 * S(t, 2)), hl=(-1.0, -.28, .54), sway=.1 * S(t), props=pr)


def a_sleep(t):
    pr = {}
    for i in range(3):
        k = (t + i / 3) % 1
        pr[f"zz{i}"] = dict(p=(.62 + .42 * k + .06 * S(k), -.3, 1.62 + .80 * k), r=(0, .25 * S(k), 0), s=(.45 + .75 * k) * min(1, 5 * k, 5 * (1 - k)))
    return pose(sq=.10 + .04 * S(t), lean=.05, pitch=-.12, eyes="shut", mouth="o" if S(t) > 0 else "flat", sway=.30 + .05 * S(t),
                hl=(-.88, -.45, .34), hr=(.88, -.45, .34), props=pr)


def a_coffee(t):
    k = max(0, min(1, (t - .38) * 8)) * max(0, min(1, (.80 - t) * 8))
    k = k * k * (3 - 2 * k)
    for i, o in enumerate(steam):
        u = (t * 2 + i / 4) % 1
        o.location = (.07 * S(u, 1, i * .3), 0, .22 + .42 * u)
        r = (.03 + .055 * u) * min(1, 5 * u, 2.5 * (1 - u)) * (1 - k) + .0005
        o.scale = (r, r, r * 1.3)
    z = .42 + .30 * k
    return pose(sq=.015 * S(t), pitch=.12 * k - .02, gy=-.5 * (1 - k), eyes="happy" if t > .30 and t < .95 else "open", mouth="smile", sway=.07 * S(t),
                hl=(-.21, -1.0, z), hr=(.23, -1.0, z), props={"mug": dict(p=(0, -1.12, z + .02), r=(-.45 * k, 0, 0), s=1.0)})


def a_love(t):
    pr = {}
    for i in range(4):
        k = (t + i / 4) % 1
        pr[f"heart{i}"] = dict(p=((-1.0, .92, -.72, 1.02)[i] + .08 * S(k), -.4, 1.05 + 1.25 * k), r=(0, .25 * S(k), 0), s=1.25 * min(1, 4 * k, 4 * (1 - k)))
    return pose(sq=.03 * S(t, 2), roll=.06 * S(t), eyes="happy", mouth="open", sway=.18 * S(t), hl=(-.32, -.95, .42), hr=(.32, -.95, .42), props=pr)


def a_idea(t):
    k = max(0, min(1, t * 7)) * max(0, min(1, (1 - t) * 9))
    pop = 1 + .25 * bump(t, .16, .1)
    h = .16 * max(0, math.sin(math.pi * max(0, min(1, (t - .06) / .3))))
    return pose(z=h, sq=-.03 * bump(t, .2, .15) + .06 * bump(t, .42, .08), wide=1.06, gy=.7, gx=.4, mouth="open", brow=-.1, sway=.15 * S(t, 2),
                hr=(.98, -.40, 1.30), hl=(-1.0, -.3, .58), props={"bulb": dict(p=(.98, -.4, 1.95), r=(0, .06 * S(t, 2), 0), s=k * pop)})


def a_stretch(t):
    k = math.sin(math.pi * t) ** 1.3
    return pose(sq=-.10 * k + .05 * bump(t, .97, .08), lean=.07 * S(t, 2) * k, eyes="shut" if k > .25 else "open", mouth="open" if k > .55 else "smile", sway=.22 * S(t, 2) * k,
                hl=(-1.02 + .04 * k, -.25, .60 + .76 * k), hr=(1.02 - .04 * k, -.25, .60 + .76 * k))


def a_dance(t):
    b = abs(S(t))
    pr = {"phones": dict(p=(0, 0, .03))}
    for i in (0, 1):
        u = (t + i * .5) % 1
        pr[f"note{i}"] = dict(p=((-1, 1)[i] * (1.05 + .08 * S(u)), -.4, 1.35 + .85 * u), r=(0, .3 * S(u), 0), s=min(1, 4 * u, 4 * (1 - u)))
    return pose(x=.07 * S(t), z=.05 * b, sq=.06 * (1 - b), lean=.11 * S(t), roll=.05 * S(t), eyes="happy", mouth="open", sway=-.3 * S(t),
                hl=(-1.04, -.3, .72 + .32 * S(t)), hr=(1.04, -.3, .72 - .32 * S(t)), fl=(0, .05 * max(0, S(t))), fr=(0, .05 * max(0, -S(t))), props=pr)


def a_drag(t):
    return pose(z=.12, sq=-.07 + .01 * S(t, 2), lean=.08 * S(t), wide=1.08, mouth="o", sway=-.2 * S(t), gy=-.4,
                hl=(-1.06, -.28, 1.12 + .08 * S(t, 2)), hr=(1.06, -.28, 1.12 - .08 * S(t, 2)), fl=(.05 * S(t, 2), -.07), fr=(.05 * S(t, 2), -.07))


ANIMS = [("idle", 24, a_idle)]
ANIMS += [(f"gaze{d}", 8, (lambda t, d=d: a_gaze(t, d))) for d in range(8)]
ANIMS += [
    ("running-right", 12, lambda t: a_run(t, 1)), ("running-left", 12, lambda t: a_run(t, -1)),
    ("waving", 16, a_wave), ("jumping", 16, a_jump), ("celebrating", 24, lambda t: a_jump(t, True)),
    ("failed", 16, a_fail), ("waiting", 16, a_wait), ("typing", 24, a_type),
    ("focus", 24, lambda t: a_type(t, False, True)), ("reading", 24, a_read), ("searching", 24, a_search), ("testing", 24, a_test),
    ("building", 24, a_build), ("thinking", 24, a_think), ("sleeping", 24, a_sleep), ("coffee", 24, a_coffee), ("love", 16, a_love),
    ("idea", 16, a_idea), ("stretching", 24, a_stretch), ("dancing", 16, a_dance), ("dragging", 12, a_drag),
]

# --------------------------------------------------------------------------- luz, camera, render
cam = bpy.data.objects.new("cam", bpy.data.cameras.new("cam"))
col.objects.link(cam)
cam.data.type = "ORTHO"
cam.data.ortho_scale = 2.95  # altura (lado maior do quadro)
tilt = math.radians(7)
target = Vector((0, 0, 1.27))
cam.location = target + Vector((0, -8 * math.cos(tilt), 8 * math.sin(tilt)))
cam.rotation_euler = (math.pi / 2 - tilt, 0, 0)
scene.camera = cam


def area(loc, energy, size, color):
    l = bpy.data.lights.new("l", "AREA")
    l.energy, l.size, l.color = energy, size, srgb(color)[:3]
    o = bpy.data.objects.new("l", l)
    col.objects.link(o)
    o.location = loc
    o.rotation_euler = (Vector((0, 0, .8)) - Vector(loc)).to_track_quat("-Z", "Y").to_euler()


area((-3.2, -4.0, 5.0), 420, 2.6, "#FFF1DC")
area((4.2, -3.0, 2.2), 110, 3.5, "#DCE8FF")
area((2.6, 3.6, 4.2), 420, 2.0, "#FFE3C4")
area((-3.5, 3.0, 2.5), 200, 2.0, "#D9E6FF")
w = bpy.data.worlds.new("w")
scene.world = w
w.use_nodes = True
w.node_tree.nodes["Background"].inputs[0].default_value = srgb("#E9EDF7")
w.node_tree.nodes["Background"].inputs[1].default_value = .42

scene.render.engine = "CYCLES"
cy = scene.cycles
try:
    prefs = bpy.context.preferences.addons["cycles"].preferences
    for kind in () if "--cpu" in argv else ("OPTIX", "CUDA", "HIP", "ONEAPI"):
        try:
            prefs.compute_device_type = kind
            prefs.get_devices()
            if any(d.type == kind for d in prefs.devices):
                for d in prefs.devices:
                    d.use = d.type == kind
                cy.device = "GPU"
                print("GPU", kind)
                break
        except Exception:
            pass
except Exception as e:
    print("cpu", e)
cy.samples = 24 if PREVIEW else 32
cy.use_denoising = True
cy.max_bounces = 5
cy.transparent_max_bounces = 12
r = scene.render
r.resolution_x, r.resolution_y = 384, 416
r.film_transparent = True
r.use_persistent_data = True
r.image_settings.file_format = "PNG"
r.image_settings.color_mode = "RGBA"
scene.view_settings.view_transform = "Standard"

for name, n, fn in ANIMS:
    if ONLY and name not in ONLY:
        continue
    frames = [0, n // 3, 2 * n // 3] if PREVIEW else range(n)
    for i in frames:
        r.filepath = os.path.join(OUT, f"{name}_{i:02d}.png")
        if os.path.exists(r.filepath) and not PREVIEW:
            continue
        fn(i / n)
        bpy.ops.render.render(write_still=True)
print("PRONTO")
