"""通过 gg-core-driver 的正式 Core API 创建、关闭并只读重开物理示例。"""
import argparse
import json
import subprocess
from pathlib import Path
from uuid import uuid4

PUBLIC_E = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec"
LEGACY_A = "sha256:4f092310d60ece922e68d4d52c62160d74088fa0dbd9e78803bbfc921f386e79"


def identifier():
    return str(uuid4())


def component(kind, data):
    key = identifier()
    return key, {"id": key, "schemaVersion": 1, "enabled": True, "type": kind, "data": data}


def collider(width, height):
    return component("physics.collider2d", {
        "shape": "box", "size": {"x": width, "y": height}, "center": {"x": 0, "y": 0},
        "radius": 1, "vertices": [], "sensor": False, "material": None, "category": 0,
        "mask": "ffffffff",
    })


def entity(name, y, plane, *components):
    return {"name": name, "parentId": None, "extensions": {}, "components": dict(components),
            "transform": {"x": 0, "y": y, "rotation": 0, "scaleX": 1, "scaleY": 1},
            "spatial": {"planeId": plane, "heightOffset": 0, "vertical": {"min": 0, "max": 0},
                        "visualOffset": {"x": 0, "y": 0}}}


def run(driver, output):
    output.mkdir()
    projects = output / "projects"
    projects.mkdir()
    project, default_scene, scene, settings, plane = (identifier() for _ in range(5))
    dynamic, floor, camera = (identifier() for _ in range(3))
    folder = "physics-demo.ggproject"
    transcript = []
    with (output / "core-stderr.log").open("w", encoding="utf-8") as errors, subprocess.Popen(
        [str(driver.resolve()), str(projects.resolve())], stdin=subprocess.PIPE,
        stdout=subprocess.PIPE, stderr=errors, text=True, encoding="utf-8",
    ) as core:
        def request(op, params, project_id=project, revision=None):
            req = {"protocolVersion": "1.1", "requestId": identifier(), "op": op, "params": params}
            if project_id is not None:
                req["projectId"] = project_id
            if revision is not None:
                req["expectedRevision"] = revision
            core.stdin.write(json.dumps(req, ensure_ascii=False, separators=(",", ":")) + "\n")
            core.stdin.flush()
            raw = core.stdout.readline()
            if not raw:
                raise RuntimeError(f"{op} missing Core reply")
            reply = json.loads(raw)
            transcript.append({"request": req, "reply": reply})
            if not reply.get("ok"):
                raise RuntimeError(f"{op}: {reply}")
            return reply["data"]

        try:
            request("project.create", {"projectId": project, "name": "Box2D development fixture",
                                       "directory": folder, "settingsId": settings, "defaultSceneId": default_scene}, None)
            current = request("project.read", {})
            revision = current["headRevision"]
            author = request("document.read", {"documentId": default_scene})
            source = dict(author["body"], planes={plane: {"name": "Ground", "baseHeight": 0}}, entities={
                dynamic: entity("Dynamic box", 0, plane,
                    component("physics.body2d", {"mode": "dynamic", "mass": 1, "gravityScale": 1,
                    "linearDamping": 0, "angularDamping": 0, "fixedRotation": True, "continuous": False}),
                    collider(40, 40)),
                floor: entity("Implicit static ground", 300, plane, collider(800, 40)),
                camera: entity("Main camera", 100, plane, component("camera2d", {
                    "followEntity": None, "main": True, "projection": "orthographic",
                    "viewport": {"width": 640, "height": 360}, "zoom": 1})),
            })
            operations = [{"kind": "create_document", "documentKind": "scene", "schemaVersion": 2,
                           "documentId": scene, "body": source}]
            proposal = request("document.propose", {"operations": operations}, revision=revision)
            validation = request("document.validate", {key: proposal[key] for key in ("proposalId", "proposalHash")})
            committed = request("document.commit", {"proposalId": proposal["proposalId"],
                                "validatedHash": validation["validatedHash"]}, revision=revision)
            snapshot = request("snapshot.retain", {"snapshotId": committed["snapshotId"], "purpose": "game_export"})
            # 基础 2D 场景可以使用 A；保留 Core 实际捕获的注册表身份。
            if snapshot["schemaCatalogHash"] not in (LEGACY_A, PUBLIC_E) or snapshot["manifestFormat"] != 2:
                raise RuntimeError("Core did not persist a supported fixed snapshot")
            request("project.close", {})
            request("project.open", {"directory": folder, "mode": "read_only"}, None)
            reopened = request("document.read", {"snapshotId": snapshot["snapshotId"], "documentId": scene})
            if reopened["body"] != source or not committed["durable"]:
                raise RuntimeError("persisted scene differs after reopening")
            request("project.close", {})
            core.stdin.close()
            if core.wait(timeout=10):
                raise RuntimeError("Core driver did not shut down successfully")
        except BaseException:
            core.kill()
            raise
        finally:
            (output / "core-transcript.json").write_text(json.dumps(transcript, indent=2), encoding="utf-8")
    keys = ("projectId", "branchId", "snapshotId", "headRevision", "manifestHash", "schemaCatalogHash")
    record = {"projectRootUtf8": str((projects / folder).resolve()), "consumerId": snapshot["consumerId"],
              "snapshot": {key: snapshot[key] for key in keys}, "sceneId": scene,
              "expected": {"dynamic": dynamic, "floor": floor}}
    path = output / "fixed-snapshot.json"
    path.write_text(json.dumps(record, indent=2), encoding="utf-8")
    print(path.resolve())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("core_driver", type=Path)
    parser.add_argument("new_output_directory", type=Path)
    opts = parser.parse_args()
    run(opts.core_driver, opts.new_output_directory)
