// 三条 scene3d 作者注册的冻结原始字节（裁定 scene3d-wav-compatibility.1 第 2、3 条）。
// 预像字节摘要由运行时自检核对到 rows 声明的 schemaCatalogHash；本头文件不改写任何内容。
#pragma once
#include <cstdint>

namespace gg::scene3d_registry_rows {
struct Row {
    const char* schema_catalog_hash;
    const char* preimage_json;
    const char* registration_json;
    const char* resource_validation;
    bool may_generate_new_revision;
};

inline constexpr char d1_registration[] = R"GGD1REG({
  "version": "scene3d-core-registry.1",
  "base": "public-offline",
  "coreJson": "1.1",
  "projectFormat": 2,
  "documentKinds": [
    {
      "kind": "scene3d",
      "schemaVersion": 1,
      "schemaPointer": "/oneOf/0",
      "identityDefinitions": [
        {
          "path": "/objects/{i}",
          "type": "scene3d.object",
          "kind": "subobject",
          "scope": "self.id"
        }
      ],
      "logicalReferences": [
        {
          "sourcePath": "/objects/{i}/parent",
          "encoding": "uuid",
          "targetKind": "subobject",
          "targetType": "scene3d.object",
          "scope": "self.id",
          "ifPresent": true
        }
      ],
      "fixedVersionReferences": [],
      "mutationPaths": {
        "set_field": [
          "/name",
          "/gravity",
          "/moveSpeed",
          "/resources",
          "/objects",
          "/objects/{i}/name",
          "/objects/{i}/parent",
          "/objects/{i}/transform",
          "/objects/{i}/transform/translation",
          "/objects/{i}/transform/rotation",
          "/objects/{i}/transform/scale",
          "/objects/{i}/collider",
          "/objects/{i}/character",
          "/objects/{i}/model",
          "/objects/{i}/key",
          "/objects/{i}/door",
          "/objects/{i}/checkpoint",
          "/objects/{i}/trigger"
        ],
        "remove_field": [
          "/objects/{i}/parent"
        ]
      }
    }
  ]
}
)GGD1REG";
inline constexpr char d1_preimage[] = R"GGD1PRE({
  "format": "gg-core-author-registry-scene3d/1",
  "baseRegistryHash": "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec",
  "documentSchemaSha256": "sha256:58de0433ffa219d4bce87ffa65092bd79cb43713b21a50050c9b1579eea8f915",
  "authorSchemaSha256": "sha256:f9bffe87af2adccb99f9215f7a3d6412c3c72981573738c250f98a275e0b9b23",
  "registrationSha256": "sha256:151515ac1d1d24f5f2da88166cee346c3ea88bd6c5cc26bf87448732c0ed6487",
  "semanticRulesVersion": "core-model.scene3d.1",
  "coreProtocol": "1.1",
  "projectFormat": 2
}
)GGD1PRE";
inline constexpr char field_units_registration[] = R"GGFDREG({
  "version": "scene3d-core-registry.1",
  "base": "public-offline",
  "coreJson": "1.1",
  "projectFormat": 2,
  "documentKinds": [
    {
      "kind": "scene3d",
      "schemaVersion": 1,
      "schemaPointer": "/oneOf/0",
      "identityDefinitions": [
        {
          "path": "/objects/{i}",
          "type": "scene3d.object",
          "kind": "subobject",
          "scope": "self.id"
        }
      ],
      "logicalReferences": [
        {
          "sourcePath": "/objects/{i}/parent",
          "encoding": "uuid",
          "targetKind": "subobject",
          "targetType": "scene3d.object",
          "scope": "self.id",
          "ifPresent": true
        }
      ],
      "fixedVersionReferences": [],
      "mutationPaths": {
        "set_field": [
          "/name",
          "/gravity",
          "/moveSpeed",
          "/resources",
          "/objects",
          "/objects/{i}/name",
          "/objects/{i}/parent",
          "/objects/{i}/transform",
          "/objects/{i}/transform/translation",
          "/objects/{i}/transform/rotation",
          "/objects/{i}/transform/scale",
          "/objects/{i}/collider",
          "/objects/{i}/character",
          "/objects/{i}/model",
          "/objects/{i}/key",
          "/objects/{i}/door",
          "/objects/{i}/checkpoint",
          "/objects/{i}/trigger"
        ],
        "remove_field": [
          "/objects/{i}/parent"
        ]
      },
      "fieldUnits": {
        "/gravity": "m/s^2",
        "/moveSpeed": "m/s",
        "/objects/{i}/transform/translation": "m",
        "/objects/{i}/transform/rotation": "quaternion",
        "/objects/{i}/transform/scale": "ratio",
        "/objects/{i}/collider/size": "m",
        "/objects/{i}/collider/rise": "m",
        "/objects/{i}/character/height": "m",
        "/objects/{i}/character/radius": "m",
        "/objects/{i}/trigger/size": "m"
      }
    }
  ]
}
)GGFDREG";
inline constexpr char field_units_preimage[] = R"GGFDPRE({
  "format": "gg-core-author-registry-scene3d/1",
  "baseRegistryHash": "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec",
  "documentSchemaSha256": "sha256:58de0433ffa219d4bce87ffa65092bd79cb43713b21a50050c9b1579eea8f915",
  "authorSchemaSha256": "sha256:f9bffe87af2adccb99f9215f7a3d6412c3c72981573738c250f98a275e0b9b23",
  "registrationSha256": "sha256:e48c3cd42be27476dc7bb32200afe42f10753026f2ed626228fd2266fd5778bd",
  "semanticRulesVersion": "core-model.scene3d.1",
  "coreProtocol": "1.1",
  "projectFormat": 2
}
)GGFDPRE";

// 历史行按 scene3d-registry-rows.json 的 uses 登记：仅历史读取与工程打开，不产生新修订。
inline constexpr Row historical_rows[] = {
    {"sha256:9bc8a392b12f3c0085feebbc696074de2b023fc040e50d6ebc18ff41424a36aa", d1_preimage, d1_registration, "strict_d1", false},
    {"sha256:a9b772c12d28b6d0d129f11e25d135147a0293287bd58a0ed91eaffca4951fd8", field_units_preimage, field_units_registration, "field_units_transition", false},
};
inline constexpr std::size_t historical_row_count = 2;
}
