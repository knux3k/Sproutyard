"""Writes the license records (asset.json) of what this folder's own tools made."""
import json, os
A = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../assets")
for folder, name, tool in (("models", "Many Hands models", "tools/models.py"), ("ground", "Many Hands ground", "tools/ground.py"),
                           ("ui", "Many Hands screen plates", "tools/ui.py"), ("sfx", "Many Hands sounds", "tools/ui.py")):
    files = sorted(f for f in os.listdir(f"{A}/{folder}") if f != "asset.json")
    json.dump({"files": [{"path": f} for f in files], "format": "marionette.pool_asset/1", "license": "CC0-1.0", "name": name,
               "source": {"author": "Marionette Contributors", "origin": "made", "tool": tool}}, open(f"{A}/{folder}/asset.json", "w"), indent=2)
