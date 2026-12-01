#pragma once
#include "core/document/model_v2.hpp"

namespace gg::map_model {
bool supports(const Document& document);
void validate(const Document& document);
std::vector<ObjectIdentity> identities(const Document& document);
std::vector<Reference> references(const Document& document);
std::vector<std::string> field_path(const Document& document, const std::string& path, bool remove);
void validate_state(const State& state);
}
