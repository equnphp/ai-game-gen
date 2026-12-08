// 精灵动画注册：仅向作者模型暴露已冻结合同及其绑定结果。
#pragma once
#include "core/schema/value.hpp"
#include <optional>
#include <string>
namespace gg::animation_registry {
inline constexpr char schema_catalog_hash[] = "sha256:361baf52af192cf0ba35d001ef787259787fea450c04423e8d859f191f6bc950";
inline constexpr char registration_hash[] = "sha256:4578f4fa868bd08099c3444e63ff99318ae1e826a6a83840d23ebad2fa0103c1";
inline constexpr char tint_catalog_hash[] = "sha256:610a1735717e1d8b0a65f79e0149bf6249fabdecdce8885877b46d8b5f1c8586";
inline constexpr char tint_registration_hash[] = "sha256:dcabc85a203a60f48e887c715cbef5a615f8352a6109ef6746676b52a04ac4ac";
const std::optional<std::string>& bound_registry_hash();
const std::optional<std::string>& bound_tint_registry_hash();
const Json& author_schema();
const Json& registration();
} // namespace gg::animation_registry
