"""Build the nested-HUD helper without recompiling any game classes.

Arguments: java.exe ffdec-cli.jar RABCDAsm-directory output-directory
"""
import json
import struct
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

java, ffdec, rabc, output = map(Path, sys.argv[1:])
asset = Path(__file__).resolve().parent.parent
baseline = asset.parent / "chat-paste/chat_paste_ui.swf"
output.mkdir(parents=True, exist_ok=True)

def run(*args):
    subprocess.run([str(arg) for arg in args], check=True)

run(java, "-jar", ffdec, "-swf2xml", baseline, output / "hud.xml")
tags = list(ET.parse(output / "hud.xml").getroot().find("tags"))
shapes = {int(t.attrib["shapeId"]): t for t in tags if "shapeId" in t.attrib}
sprites = {int(t.attrib["spriteId"]): t for t in tags if "spriteId" in t.attrib}

def geometry(character, bitmap_id):
    if character == bitmap_id:
        return None  # The final, full frame contains a Bitmap directly.
    shape = shapes[character]
    fills = shape.findall("./shapes/fillStyles/fillStyles/item")
    assert len(fills) == 1 and fills[0].attrib["fillStyleType"] == "64"
    assert int(fills[0].attrib["bitmapId"]) == bitmap_id
    assert not shape.findall("./shapes/lineStyles/lineStyles/item")
    m = fills[0].find("bitmapMatrix").attrib
    assert m.get("hasRotate") == "false"
    matrix = [float(m.get("scaleX", 1)) / 20, 0, 0,
              float(m.get("scaleY", 1)) / 20,
              int(m.get("translateX", 0)) / 20, int(m.get("translateY", 0)) / 20]
    x = y = 0
    path = [1, 0, 0]
    for record in shape.findall("./shapes/shapeRecords/item"):
        a = record.attrib
        kind = a["type"]
        if kind == "StyleChangeRecord":
            assert a.get("stateNewStyles") != "true"
            if a.get("stateMoveTo") == "true":
                x, y = int(a["moveDeltaX"]), int(a["moveDeltaY"])
                path.extend([1, x / 20, y / 20])
        elif kind == "StraightEdgeRecord":
            x += int(a.get("deltaX", 0))
            y += int(a.get("deltaY", 0))
            path.extend([2, x / 20, y / 20])
        elif kind == "CurvedEdgeRecord":
            cx, cy = x + int(a["controlDeltaX"]), y + int(a["controlDeltaY"])
            x, y = cx + int(a["anchorDeltaX"]), cy + int(a["anchorDeltaY"])
            path.extend([3, cx / 20, cy / 20, x / 20, y / 20])
        else:
            assert kind == "EndShapeRecord", kind
    return {"matrix": matrix, "path": path}

paths = {}
for layer, sprite, bitmap in [("Fill", 527, 427), ("FillTintablePortion", 548, 528)]:
    frames, current = [], None
    for record in sprites[sprite].findall("./subTags/item"):
        a = record.attrib
        if "PlaceObject" in a["type"] and "characterId" in a:
            current = int(a["characterId"])
        if a["type"] == "ShowFrameTag":
            frames.append(None if current is None else geometry(current, bitmap))
    assert len(frames) == 101 and frames[0] is None and frames[-1] is None
    paths[layer] = frames

scaffold = output / "helper.main.asasm"
scaffold.write_bytes((asset / "build/helper.main.asasm").read_bytes())
run(rabc / "rabcasm.exe", scaffold)
abc = (output / "helper.main.abc").read_bytes()
base = baseline.read_bytes()
end = 8 + (5 + 4 * (base[8] >> 3) + 7) // 8 + 4

def tag(kind, data):
    return struct.pack("<HI", (kind << 6) | 63, len(data)) + data

swf = base[:end] + tag(69, struct.pack("<I", 8))
swf += tag(82, b"\0\0\0\0HbxBoostMeter\0" + abc) + b"\x40\0\0\0"
swf = swf[:4] + struct.pack("<I", len(swf)) + swf[8:]
(output / "helper.swf").write_bytes(swf)
scripts = output / "scripts"
scripts.mkdir(exist_ok=True)
source = (asset / "HbxBoostMeter.as").read_text(encoding="utf-8")
(scripts / "HbxBoostMeter.as").write_text(
    source.replace("__GEOMETRY__", json.dumps(paths, separators=(",", ":"))), encoding="utf-8")
run(java, "-jar", ffdec, "-importScript", output / "helper.swf", output / "compiled.swf", scripts)
assert (output / "compiled.swf").is_file()
run(rabc / "abcexport.exe", output / "compiled.swf")
compiled = (output / "compiled-0.abc").read_bytes()
assert len(compiled) > len(abc), "The helper source was not compiled"
(asset / "live_boost.abc").write_bytes(compiled)
print("Built live_boost.abc:", len(compiled), "bytes; 101 frames per fill layer")
