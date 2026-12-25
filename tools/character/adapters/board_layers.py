"""Host-only layer inspection and rendering in a disposable GIMP process."""
import asyncio
import json
import sys
from pathlib import Path

from gimp_mcp.bridge import BridgeClient
from gimp_mcp.headless import HeadlessGimp
from gimp_mcp.server import build_server


async def render(engine, strengths):
    server = build_server(BridgeClient(engine.endpoint), toolsets="core,layers,formats")

    async def call(tool, **args):
        result = await server.call_tool(tool, args)
        if result.is_error:
            raise ValueError(str(result.content[0])[:400])
        return result.structured_content

    async def export(image, name):
        result = await call("gimp_export_as", image=image, path=str(Path.cwd() / name),
                            options={"save-transparent": True, "bkgd": False, "time": False, "interlaced": False})
        if result["options"].get("save-transparent") is not True:
            raise ValueError("Transparent RGB was discarded")

    try:
        (opened,) = (await call("gimp_status"))["images"]
        image = opened["id"]
        doc = await call("gimp_inspect_image", image=image)
        bottom, *layers = reversed(doc["layers"])
        if not bottom["visible"] or bottom["children"] is not None or not layers:
            raise ValueError("A trial needs a base and separate effects")
        if any(not layer["visible"] or layer["opacity"] <= 0 for layer in layers):
            raise ValueError("Every effect must be visible")
        meta = [{key: layer[key] for key in ("name", "opacity", "mode")} for layer in layers]
        if strengths is None:
            async def visible(layer, value):
                await call("gimp_set_layer_properties", item=layer["id"], visible=value)

            async def inspect_effects(siblings, prefix):
                # Keep only the base and the path to this effect visible.
                # Inspect a group both as a unit and one child at a time.
                for index, layer in enumerate(siblings):
                    name = f"{prefix}{index}"
                    await visible(layer, True)
                    await export(image, f"checks/{name}.png")
                    children = layer["children"]
                    if children:
                        for child in children:
                            await visible(child, False)
                        await inspect_effects(children, name + "-")
                    await visible(layer, False)

            await export(image, "result.png")
            for layer in layers:
                await visible(layer, False)
            await export(image, "base.png")
            await inspect_effects(layers, "")
        else:
            for layer, amount in zip(layers, strengths, strict=True):
                if type(amount) is not int or not 0 <= amount <= 100:
                    raise ValueError("Invalid layer percentage")
                await call("gimp_set_layer_properties", item=layer["id"], visible=amount > 0,
                           opacity=layer["opacity"] * amount / 100)
            await export(image, "result.png")
        Path("layers.json").write_text(json.dumps(meta, ensure_ascii=False), encoding="utf-8")
    finally:
        await server.gimp_toolkit.bridge.close()


def main():
    console, xcf = sys.argv[1:]
    strengths = json.load(sys.stdin)
    engine = HeadlessGimp(console=console, open_files=[Path(xcf)], load_fonts=False)
    engine.config_dir.mkdir()
    (engine.config_dir / "gimprc").write_text("(check-updates no)\n", encoding="utf-8")
    with engine:
        asyncio.run(render(engine, strengths))


if __name__ == "__main__":
    main()
