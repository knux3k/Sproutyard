"""Makes the small STEP files the engine's CAD tests read (decision 0790, roadmap AST-17).

Needs cadquery (`pip install cadquery`). Run from the repository root:
    python3 tools/cad/make_fixtures.py crates/engine-step/tests/fixtures

The files are made for the purpose and hold nothing from any game. `shed.step` is an assembly
model > stage > part in millimetres, Z up, front facing -Y, parts named `<material>.<number>`
with numbers that restart in each stage, a colour on each part and each part placed in its own
frame. Between them its faces cover planes, cylinders, cones, spheres, tori, B-splines,
extrusions, revolutions, a face with a hole and a solid with an inner void. The tests make
their damaged copies of it themselves, one fault each. `small.step`, three parts, seeds the
hostile-input test. `stages.step` is a box building of two stages whose parts repeat a name
(`wood_oak.001` in each), for pieces and structure files. `wear.step` is a box shut inside a
hollow block, a like box outside it and two equal planks along their grain, for baked wear.
"""
import os
import sys

import cadquery as cq
from OCP.BRepBuilderAPI import BRepBuilderAPI_NurbsConvert

COLOURS = {
    "stone_grey": (0.5, 0.5, 0.52),
    "wood_oak": (0.55, 0.38, 0.2),
    "felt_blue": (0.2, 0.3, 0.55),
    "iron_dark": (0.15, 0.15, 0.16),
    "clay_red": (0.6, 0.3, 0.2),
}


def nurbs(shape):
    return cq.Shape.cast(BRepBuilderAPI_NurbsConvert(shape.wrapped, True).Shape())


def shed():
    model = cq.Assembly(name="shed")

    def stage(name, parts):
        st = cq.Assembly(name=name)
        for i, (mat, shape, loc) in enumerate(parts, 1):
            st.add(shape, name=f"{mat}.{i:03d}", loc=loc, color=cq.Color(*COLOURS[mat]))
        model.add(st, name=name)

    # Grain along local Z: a beam lying along X is turned a quarter about Y.
    along_x = lambda x, y, z: cq.Location(cq.Vector(x, y, z), cq.Vector(0, 1, 0), 90)
    at = lambda x, y, z: cq.Location(cq.Vector(x, y, z))
    hollow = cq.Workplane("XY").box(30, 30, 30).val().cut(cq.Workplane("XY").box(14, 14, 14).val())
    stage("1_footing", [
        ("stone_grey", hollow, at(-40, 0, 15)),
        ("stone_grey", nurbs(cq.Workplane("XY").box(24, 18, 12).edges().fillet(3).val()), at(40, 0, 6)),
    ])
    post = cq.Workplane("XY").rect(10, 10).extrude(80).edges("|Z").fillet(1.5).val()
    beam = cq.Workplane("XY").rect(8, 8).extrude(100).faces(">Y").workplane().center(0, 50).hole(3).val()
    stage("2_frame", [
        ("wood_oak", nurbs(post), at(-40, 0, 30)),
        ("wood_oak", nurbs(post), at(40, 0, 30)),
        ("wood_oak", beam, along_x(-50, 0, 114)),
    ])
    sheet = (cq.Workplane("XY").rect(60, 3).workplane(offset=50).center(0, 4).rect(58, 3)
             .workplane(offset=50).center(0, -4).rect(60, 3).loft(ruled=False).val())
    stage("4_roof", [
        ("felt_blue", sheet, cq.Location(cq.Vector(0, -30, 118), cq.Vector(1, 0, 0), -60)),
        ("felt_blue", sheet, cq.Location(cq.Vector(0, 30, 118), cq.Vector(1, 0, 0), -120)),
    ])
    profile = cq.Workplane("XY").spline([(0, 0), (6, 1), (9, 4), (8, 8), (3, 9), (-1, 5)], periodic=True).close()
    vase = (cq.Workplane("XZ").moveTo(0, 0).lineTo(5, 0)
            .spline([(6, 7), (3, 17), (4, 24)], includeCurrent=True).lineTo(0, 24).close()
            .revolve(360, (0, 0, 0), (0, 1, 0)).val())
    stage("5_fittings", [
        ("iron_dark", cq.Workplane("XY").circle(1.5).extrude(10).faces(">Z").chamfer(0.5).val(), at(0, -6, 60)),
        ("iron_dark", cq.Solid.makeSphere(4), at(20, -8, 80)),
        ("iron_dark", cq.Solid.makeTorus(4, 0.8), at(-20, -8, 80)),
        ("clay_red", profile.extrude(20).val(), at(60, -20, 0)),
        ("clay_red", vase, at(80, -20, 0)),
    ])
    return model


def small():
    # Three small parts for the hostile-input seed: a short file keeps each mutation quick.
    model = cq.Assembly(name="small")
    st = cq.Assembly(name="1_parts")
    peg = cq.Workplane("XY").circle(1.5).extrude(10).faces(">Z").chamfer(0.5).val()
    st.add(peg, name="iron_dark.001", color=cq.Color(*COLOURS["iron_dark"]))
    st.add(cq.Solid.makeTorus(4, 0.8), name="iron_dark.002", loc=cq.Location(cq.Vector(10, 0, 0)),
           color=cq.Color(*COLOURS["iron_dark"]))
    stone = nurbs(cq.Workplane("XY").box(6, 4, 3).edges("|Z").fillet(1).val())
    st.add(stone, name="stone_grey.003", loc=cq.Location(cq.Vector(-10, 0, 0)),
           color=cq.Color(*COLOURS["stone_grey"]))
    model.add(st, name="1_parts")
    return model


def stages():
    # Two stages, each with a `wood_oak.001`: a part reached by its path, not its name alone.
    model = cq.Assembly(name="stages")
    box = lambda x, y, z: cq.Workplane("XY").box(x, y, z).val()
    at = lambda x, y, z: cq.Location(cq.Vector(x, y, z))
    base = cq.Assembly(name="1_base")
    base.add(box(60, 40, 10), name="stone_grey.001", loc=at(0, 0, 5), color=cq.Color(*COLOURS["stone_grey"]))
    base.add(box(60, 4, 4), name="wood_oak.001", loc=at(0, 0, 12), color=cq.Color(*COLOURS["wood_oak"]))
    model.add(base, name="1_base")
    roof = cq.Assembly(name="2_roof")
    roof.add(box(64, 22, 3), name="felt_blue.001", loc=at(0, -11, 15.5), color=cq.Color(*COLOURS["felt_blue"]))
    roof.add(box(64, 22, 3), name="felt_blue.002", loc=at(0, 11, 15.5), color=cq.Color(*COLOURS["felt_blue"]))
    roof.add(box(64, 4, 4), name="wood_oak.001", loc=at(0, 0, 19), color=cq.Color(*COLOURS["wood_oak"]))
    model.add(roof, name="2_roof")
    return model


def wear():
    # Baked wear (AST-21): a box shut inside a hollow block sees no open air, a like box outside
    # does; two equal planks along X, their frames' Z along the grain, lie on the ground.
    model = cq.Assembly(name="wear")
    box = lambda x, y, z: cq.Workplane("XY").box(x, y, z).val()
    at = lambda x, y, z: cq.Location(cq.Vector(x, y, z))
    along_x = lambda x, y, z: cq.Location(cq.Vector(x, y, z), cq.Vector(0, 1, 0), 90)
    st = cq.Assembly(name="1_parts")
    st.add(box(40, 40, 40).cut(box(30, 30, 30)), name="stone_grey.001", loc=at(0, 0, 20),
           color=cq.Color(*COLOURS["stone_grey"]))
    st.add(box(6, 6, 6), name="iron_dark.001", loc=at(0, 0, 20), color=cq.Color(*COLOURS["iron_dark"]))
    st.add(box(6, 6, 6), name="iron_dark.002", loc=at(45, 0, 3), color=cq.Color(*COLOURS["iron_dark"]))
    plank = box(4, 8, 40)
    st.add(plank, name="wood_oak.001", loc=along_x(0, 40, 2), color=cq.Color(*COLOURS["wood_oak"]))
    st.add(plank, name="wood_oak.002", loc=along_x(0, 55, 2), color=cq.Color(*COLOURS["wood_oak"]))
    model.add(st, name="1_parts")
    return model


def main(out):
    os.makedirs(out, exist_ok=True)
    good = os.path.join(out, "shed.step")
    shed().save(good, exportType="STEP", mode="default", write_pcurves=True)
    small().save(os.path.join(out, "small.step"), exportType="STEP", mode="default", write_pcurves=True)
    stages().save(os.path.join(out, "stages.step"), exportType="STEP", mode="default", write_pcurves=True)
    wear().save(os.path.join(out, "wear.step"), exportType="STEP", mode="default", write_pcurves=True)
    for f in sorted(os.listdir(out)):
        print(f, os.path.getsize(os.path.join(out, f)))


if __name__ == "__main__":
    main(sys.argv[1])
