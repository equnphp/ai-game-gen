"""生成公开 Core 离线导出注册表及文档合同。"""

import argparse
from dataclasses import dataclass
import hashlib
import json
from pathlib import Path


BASE = "sha256:622825a76c96338af8c7605bc0adcd9f4c117ad0eb8af4bdb7c6cc6daed5f575"
EXPECTED_MODEL = "sha256:ac0178c81342119164e9d9d46bcbca4294ec08797d57d0272af44bf84807566d"
EXPECTED_REGISTRY = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec"
INPUTS = (
    "core/document/map_model.cpp",
    "core/document/map_model.hpp",
    "core/document/map_state.cpp",
    "core/schema/text-map/documents.schema.json",
    "core/schema/text-map/registration.json",
)
DOCUMENT = ("project.export", 2)
UUID_V4 = r"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$"
APK_PACKAGE = r"^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z][A-Za-z0-9_]*)+$"
APK_VERSION_MIN = 1
TARGET_PROFILES = {
    "apk": "apk-webview-v1",
    "cocos": "cocos-creator-3.8",
    "douyin": "douyin-v1",
    "godot": "godot-4.5",
    "h5": "h5-v1",
    "laya": "layaair-3.3",
    "wechat": "wechat-v1",
}
SCENE_REFERENCE = ("document", "scene", None)


@dataclass(frozen=True)
class Field:
    shape: str | tuple[str, ...]
    atomic_set: bool = False


# 这张类型表同时驱动身份投影、公开描述、逻辑引用及整字段写入口。
RECORDS = {
    "root": {
        "appDisplayName": Field("str1_80", atomic_set=True),
        "display": Field("display", atomic_set=True),
        "entryScene": Field("sceneDocumentReference", atomic_set=True),
        "environment": Field("null"),
        "identity": Field("identity", atomic_set=True),
        "moduleOverrides": Field("emptyObject"),
        "profileId": Field("str0_4096"),
        "publicOptions": Field("emptyObject"),
        "target": Field("targetKey"),
    },
    "display": {
        "fit": Field(("contain", "cover", "expand")),
        "height": Field("uint32_positive"),
        "orientation": Field(("portrait", "landscape", "auto")),
        "width": Field("uint32_positive"),
    },
    "identity": {
        "appId": Field("str0_4096"),
        "packageId": Field("str0_4096"),
        "versionCode": Field("uint32"),
        "versionName": Field("str0_4096"),
    },
}


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False,
                      allow_nan=False).encode("utf-8")


def digest(value):
    return "sha256:" + hashlib.sha256(value).hexdigest()


def closed_object(properties):
    return {"type": "object", "properties": properties, "required": sorted(properties),
            "additionalProperties": False}


def field_schema(shape):
    if isinstance(shape, tuple):
        return {"enum": shape}
    if shape in RECORDS:
        return closed_object({name: field_schema(field.shape) for name, field in RECORDS[shape].items()})
    if shape == "sceneDocumentReference":
        kind, type_name, scope = SCENE_REFERENCE
        return closed_object({
            "kind": {"const": kind},
            "type": {"const": type_name},
            "scopeDocumentId": {"const": scope},
            "id": {"type": "string", "pattern": UUID_V4},
        })
    primitives = {
        "str0_4096": {"type": "string", "minLength": 0, "maxLength": 4096},
        "str1_80": {"type": "string", "minLength": 1, "maxLength": 80},
        "uint32": {"type": "integer", "minimum": 0, "maximum": 4294967295},
        "uint32_positive": {"type": "integer", "minimum": 1, "maximum": 4294967295},
        "null": {"type": "null"},
        "emptyObject": {"type": "object", "maxProperties": 0, "additionalProperties": False},
        "targetKey": {"enum": sorted(TARGET_PROFILES)},
    }
    return primitives[shape]


def export_schema():
    body = field_schema("root")
    alternatives = []
    for target, profile in sorted(TARGET_PROFILES.items()):
        properties = {"target": {"const": target}, "profileId": {"const": profile}}
        if target == "apk":
            properties["identity"] = {"properties": {
                "packageId": {"pattern": APK_PACKAGE},
                "versionCode": {"minimum": APK_VERSION_MIN},
            }}
        alternatives.append({"properties": properties})
    # 基础 body 已限定所有成员及类型，分支只细化目标配对与 APK 条件。
    body["oneOf"] = alternatives
    return closed_object({
        "kind": {"const": DOCUMENT[0]},
        "schemaVersion": {"const": DOCUMENT[1]},
        "body": body,
    })


def export_rules():
    return {
        "document": DOCUMENT,
        "atomicSets": sorted(name for name, field in RECORDS["root"].items() if field.atomic_set),
        "removals": [],
        "referenceFields": {
            name: SCENE_REFERENCE
            for name, field in RECORDS["root"].items()
            if field.shape == "sceneDocumentReference"
        },
        "targetProfiles": TARGET_PROFILES,
        "apkPackageRegex": APK_PACKAGE,
        "apkVersionCodeMin": APK_VERSION_MIN,
    }


def generate(source, output):
    base = digest((source / "core/schema/st01-registry.preimage.json").read_bytes())
    if base != BASE:
        raise ValueError(f"Public Core base registry digest mismatch: {base}")
    rules = export_rules()
    model = canonical({
        **rules,
        "format": "gg-export-source-model/1",
        "limitsFromParent": True,
        "newStableSubobjects": [],
        "objectPolicy": "all-listed-fields-required-no-additional",
        "objects": {
            name: {field_name: field.shape for field_name, field in record.items()}
            for name, record in RECORDS.items()
        },
    })
    model_hash = digest(model)
    if model_hash != EXPECTED_MODEL:
        raise ValueError(f"Public export type projection digest mismatch: {model_hash}")
    preimage = canonical({
        "format": "gg-core-author-public-offline/1",
        "baseRegistryHash": base,
        "coreProtocol": "1.1",
        "exportModelSha256": model_hash,
        "format2Selector": "public-map-or-project-export-v1",
        "inputs": {f"native/{name}": digest((source / name).read_bytes()) for name in INPUTS},
        "referencePolicy": "whole-candidate-typed-and-scoped-v1",
    })
    registry = digest(preimage)
    if registry != EXPECTED_REGISTRY:
        raise ValueError(f"Public Core registry digest mismatch: {registry}")
    # 摘要绑定全部通过后才生成输出，避免在构建目录下留下未核验的注册描述。
    files = {
        "public-registry.preimage.json": preimage,
        "public-export-model.json": model,
        "public-export.schema.json": canonical(export_schema()),
        "public-export.rules.json": canonical(rules),
    }
    output.mkdir(parents=True, exist_ok=True)
    for name, contents in files.items():
        path = output / name
        if not path.is_file() or path.read_bytes() != contents:
            path.write_bytes(contents)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native_source_dir", type=Path)
    parser.add_argument("build_output_dir", type=Path)
    args = parser.parse_args()
    try:
        generate(args.native_source_dir, args.build_output_dir)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Public Core registry: {error}\n")


if __name__ == "__main__":
    main()
