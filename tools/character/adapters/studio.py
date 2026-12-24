"""Isolate one gimp-mcp session. File capabilities are owned by the host."""
import json
import os
import re
import sys
from pathlib import Path
from uuid import uuid4

from gimp_mcp.bridge import BridgeClient
from gimp_mcp.headless import HeadlessGimp
from gimp_mcp.server import build_server
from gimp_mcp.toolkit import READ_ONLY, MUTATING
from mcp.server.mcpserver import MCPServer

# The tool schemas and implementations come from the installed gimp-mcp package.
# No batch/eval, network, plug-in management, or unscoped file operations.
SETS = "core,files,layers,transform,selection,paint,filters,history,analysis,color,channels,geometry,painting,compose,paths"
EXCLUDED = {
    "gimp_open_image", "gimp_import_layer", "gimp_save_image", "gimp_export_image",
    "gimp_enable_toolsets", "gimp_list_toolsets", "gimp_import_svg_paths", "gimp_export_path_svg",
}


class Studio(MCPServer):
    def __init__(self, engine, folder, *, paint_only=False):
        super().__init__(name="artwork", log_level="WARNING")
        # Format-specific export is host-only. Keep it out of the agent's SETS.
        self.gimp = build_server(BridgeClient(engine.endpoint), toolsets=SETS + ",formats")
        self.folder = folder
        self.allowed = {name for name, entry in self.gimp.gimp_toolkit.catalog.items()
                        if entry.toolset in SETS.split(",") and name not in EXCLUDED}
        if not paint_only:
            self.add_tool(self.generated_images, annotations=READ_ONLY)
            self.add_tool(self.open_candidate, annotations=MUTATING)
        self.add_tool(self.submit_artwork, annotations=MUTATING)

    async def run_stdio_async(self):
        try:
            await super().run_stdio_async()
        finally:
            await self.gimp.gimp_toolkit.bridge.close()

    async def list_tools(self):
        exposed = [tool for tool in await self.gimp.list_tools() if tool.name in self.allowed]
        return [*await super().list_tools(), *exposed]

    async def call_tool(self, name, arguments, context=None):
        if name in self.allowed:
            return await self.gimp.call_tool(name, arguments, context)
        return await super().call_tool(name, arguments, context)

    async def invoke(self, name, **arguments):
        result = await self.gimp.call_tool(name, arguments)
        if result.is_error:
            raise ValueError(str(result.content[0])[:400])
        return result.structured_content

    def generated_images(self) -> list[str]:
        """List filenames from this producer's built-in ImageGen calls."""
        return sorted(p.name for p in self._generated() if not p.is_symlink() and p.is_file())

    def _generated(self):
        events = self.folder / "events.jsonl"
        with events.open(encoding="utf-8-sig") as stream:
            event = json.loads(stream.readline())
        thread = event["thread_id"]
        if event["type"] != "thread.started" or not re.fullmatch(r"[a-fA-F0-9-]{36}", thread):
            raise ValueError("Missing thread identity")
        base = Path(os.environ["NEKOS_GENERATIONS"]) / thread
        if base.resolve().parent != base.parent.resolve():
            raise ValueError("Invalid generation source")
        return base.glob("*.png")

    async def open_candidate(self, filename: str, image: str | None = None) -> dict:
        """Open a generated PNG in GIMP, or place it in an existing image as a new layer."""
        if filename not in self.generated_images():
            raise ValueError("Select one name from generated_images")
        source = next(p for p in self._generated() if p.name == filename)
        if image is None:
            return await self.invoke("gimp_open_image", path=str(source))
        return await self.invoke("gimp_import_layer", image=image, path=str(source))

    async def submit_artwork(self, image: str) -> dict:
        """Save this version as XCF and PNG. Return its submission ID. You may keep refining."""
        key = uuid4().hex
        folder = self.folder / key
        folder.mkdir()
        await self.invoke("gimp_save_image", image=image, path=str(folder / "master.xcf"))
        # Default PNG export discards RGB under zero alpha, invalidating
        # protected pixels even when no edits were made.
        result = await self.invoke(
            "gimp_export_as", image=image, path=str(folder / "candidate.png"),
            options={"save-transparent": True, "bkgd": False, "time": False, "interlaced": False},
        )
        if result["options"].get("save-transparent") is not True:
            raise ValueError("PNG export did not preserve transparent colors")
        status = await self.invoke("gimp_status")
        info = next(item for item in status["images"] if item["id"] == image)
        return dict(submission=key, width=info["width"], height=info["height"])


def main():
    job, console, cwd, *options = sys.argv[1:]
    if options not in ([], ["--paint-only"]):
        raise ValueError("Unknown workshop option")
    folder = Path(job).resolve(strict=True)
    inputs = sorted(Path(cwd).glob("*.png"))
    if not inputs:
        raise ValueError("Missing workshop input")
    engine = HeadlessGimp(console=console, open_files=inputs, load_fonts=False)
    engine.config_dir.mkdir()
    (engine.config_dir / "gimprc").write_text("(check-updates no)\n", encoding="utf-8")
    with engine:
        (folder / "gimp.pid").write_text(str(engine.process.pid), encoding="ascii")
        Studio(engine, folder, paint_only=bool(options)).run("stdio")


if __name__ == "__main__":
    main()
