// Converted from the chat template of ai-sage/GigaChat4-37B-A4B-bf16 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let json_schema_to_typescript_0 = ctx["json_schema_to_typescript"];
  let render_tool_namespace_0 = ctx["render_tool_namespace"];
  let align_json_order_to_schema_0 = ctx["align_json_order_to_schema"];
  let render_examples_0 = ctx["render_examples"];
  let render_role_message_0 = ctx["render_role_message"];
  let render_function_descriptions_0 = ctx["render_function_descriptions"];
  let render_gcml_parameter_0 = ctx["render_gcml_parameter"];
  let render_gcml_invoke_0 = ctx["render_gcml_invoke"];
  let render_gcml_tool_calls_0 = ctx["render_gcml_tool_calls"];
  let render_function_response_0 = ctx["render_function_response"];
  let render_function_responses_0 = ctx["render_function_responses"];
  let add_tokens_0 = ctx["add_tokens"];
  let ns_0 = ctx["ns"];
  let FUNCTION_ID2DESCRIPTION_PAIRS_0 = ctx["FUNCTION_ID2DESCRIPTION_PAIRS"];
  let FUNCTION_ID_KEYS_0 = ctx["FUNCTION_ID_KEYS"];
  let FUNCTION_NAME_KEYS_0 = ctx["FUNCTION_NAME_KEYS"];
  let ns_text_messages_0 = ctx["ns_text_messages"];
  let messages_0 = ctx["messages"];
  let drop_history_thinking_0 = ctx["drop_history_thinking"];
  let reasoning_0 = ctx["reasoning"];
  let ns_history_0 = ctx["ns_history"];
  let ns_roles_0 = ctx["ns_roles"];
  let ns_role_presence_0 = ctx["ns_role_presence"];
  let DEFAULT_SYSTEM_0 = ctx["DEFAULT_SYSTEM"];
  let ns_state_0 = ctx["ns_state"];
  let _root_0 = ctx["_root"];
  let _rns_0 = ctx["_rns"];
  let ADDITIONAL_JSON_KEYS_0 = ctx["ADDITIONAL_JSON_KEYS"];
  let refstr_0 = ctx["refstr"];
  let segs_0 = ctx["segs"];
  let ns_p_0 = ctx["ns_p"];
  let _rns2_0 = ctx["_rns2"];
  let nsb_0 = ctx["nsb"];
  let nsu_0 = ctx["nsu"];
  let ty_raw_0 = ctx["ty_raw"];
  let ty_0 = ctx["ty"];
  let c_0 = ctx["c"];
  let props_0 = ctx["props"];
  let required_0 = ctx["required"];
  let nst_0 = ctx["nst"];
  let el_0 = ctx["el"];
  let seg_0 = ctx["seg"];
  let t_0 = ctx["t"];
  let frag_0 = ctx["frag"];
  let sub_o_0 = ctx["sub_o"];
  let sub_a_0 = ctx["sub_a"];
  let type_str_0 = ctx["type_str"];
  let default_0 = ctx["default"];
  let ns_tool_0 = ctx["ns_tool"];
  let main_body_0 = ctx["main_body"];
  let params_0 = ctx["params"];
  let param_type_0 = ctx["param_type"];
  let return_params_0 = ctx["return_params"];
  let return_type_0 = ctx["return_type"];
  let key_set_0 = ctx["key_set"];
  let properties_0 = ctx["properties"];
  let new_obj_0 = ctx["new_obj"];
  let ns_new_obj_0 = ctx["ns_new_obj"];
  let item_schema_0 = ctx["item_schema"];
  let item_0 = ctx["item"];
  let aligned_item_0 = ctx["aligned_item"];
  let ns_prompt_0 = ctx["ns_prompt"];
  let indent_0 = ctx["indent"];
  let call_0 = ctx["call"];
  let message_content_0 = ctx["message_content"];
  let ns_embed_result_0 = ctx["ns_embed_result"];
  let message_final_content_0 = ctx["message_final_content"];
  let tokenized_0 = ctx["tokenized"];
  let placeholder_0 = ctx["placeholder"];
  let function_ids_0 = ctx["function_ids"];
  let ns_current_tools_0 = ctx["ns_current_tools"];
  let content_0 = ctx["content"];
  let ns_lookup_0 = ctx["ns_lookup"];
  let inner_0 = ctx["inner"];
  let args_0 = ctx["args"];
  let ns_params_0 = ctx["ns_params"];
  let ns_inv_0 = ctx["ns_inv"];
  let ns_strip_0 = ctx["ns_strip"];
  let ns_body_0 = ctx["ns_body"];
  let body_0 = ctx["body"];
  let items_0 = ctx["items"];
  let ns_resp_0 = ctx["ns_resp"];
  let ns_group_0 = ctx["ns_group"];
  let tools_0 = ctx["tools"] ?? null;
  let id_key_0 = ctx["id_key"];
  let name_key_0 = ctx["name_key"];
  let ns_text_blocks_0 = ctx["ns_text_blocks"];
  let bos_token_0 = ctx["bos_token"];
  let ns_fr_0 = ctx["ns_fr"];
  let calls_0 = ctx["calls"];
  let ids_0 = ctx["ids"];
  let by_id_0 = ctx["by_id"];
  let fr_body_0 = ctx["fr_body"];
  let ns_think_0 = ctx["ns_think"];
  let ns_inline_0 = ctx["ns_inline"];
  let seen_0 = ctx["seen"];
  let ns_la_0 = ctx["ns_la"];
  let ns_combined_0 = ctx["ns_combined"];
  let ns_text_0 = ctx["ns_text"];
  let ns_parts_0 = ctx["ns_parts"];
  let gcml_block_0 = ctx["gcml_block"];
  let ns_names_update_0 = ctx["ns_names_update"];
  let composite_content_0 = ctx["composite_content"];
  let id_0 = ctx["id"];
  let pre_0 = ctx["pre"];
  let fc_content_0 = ctx["fc_content"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  json_schema_to_typescript_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_6 = k.caller;
    let schema_1 = p.length > 0 ? p[0] : "schema" in k ? k["schema"] : undefined;
    let indent_2 = p.length > 1 ? p[1] : "indent" in k ? k["indent"] : "";
    let indent_factor_3 = p.length > 2 ? p[2] : "indent_factor" in k ? k["indent_factor"] : 2;
    let schema_root_4 = p.length > 3 ? p[3] : "schema_root" in k ? k["schema_root"] : null;
    let ref_ns_5 = p.length > 4 ? p[4] : "ref_ns" in k ? k["ref_ns"] : null;
    let _root_7 = _root_0;
    let _rns_8 = _rns_0;
    let ADDITIONAL_JSON_KEYS_9 = ADDITIONAL_JSON_KEYS_0;
    let refstr_10 = refstr_0;
    let segs_11 = segs_0;
    let ns_p_12 = ns_p_0;
    let _rns2_13 = _rns2_0;
    let nsb_14 = nsb_0;
    let nsu_15 = nsu_0;
    let ty_raw_16 = ty_raw_0;
    let ty_17 = ty_0;
    let c_18 = c_0;
    let ns_19 = ns_0;
    let props_20 = props_0;
    let required_21 = required_0;
    let nst_22 = nst_0;
    let el_23 = el_0;
    if (J.t((schema_root_4 === null))) {
      _root_7 = schema_1;
    } else {
      _root_7 = schema_root_4;
    }
    if (J.t((ref_ns_5 === null))) {
      _rns_8 = J.call(J.namespace, J.kw({"chain": []}));
    } else {
      _rns_8 = ref_ns_5;
    }
    ADDITIONAL_JSON_KEYS_9 = ["format", "maxItems", "maximum", "minItems", "minimum", "pattern", "minLength", "maxLength", "exclusiveMinimum", "exclusiveMaximum", "multipleOf", "uniqueItems", "minProperties", "maxProperties"];
    if (J.t(!J.t(J.test("mapping", schema_1)))) {
      out.push(J.str("any"));
    } else if (J.t(J.test("string", J.call(J.attr(schema_1, "get"), "$ref")))) {
      refstr_10 = J.item(schema_1, "$ref");
      if (J.t((J.has(refstr_10, J.attr(_rns_8, "chain"))))) {
        out.push(J.str("any"));
      } else if (J.t(!J.t(J.call(J.attr(refstr_10, "startswith"), "#/")))) {
        out.push(J.str("any"));
      } else {
        segs_11 = J.call(J.attr(J.slice(refstr_10, 2, undefined, undefined), "split"), "/");
        ns_p_12 = J.call(J.namespace, J.kw({"n": _root_7}));
        {
          let _items1 = J.iter(segs_11);
          const _loop1 = J.loop(_items1);
          for (let _i1 = 0; _i1 < _items1.length; _i1++) {
            _loop1.index0 = _i1; const _it1 = _items1[_i1]; let raw_seg_24 = _it1;
            let seg_25 = seg_0;
            seg_25 = J.filter("replace", J.filter("replace", raw_seg_24, "~1", "/"), "~0", "~");
            if (J.t(((v) => J.t(v) ? (J.has(seg_25, J.attr(ns_p_12, "n"))) : v)(J.test("mapping", J.attr(ns_p_12, "n"))))) {
              J.setattr(ns_p_12, "n", J.item(J.attr(ns_p_12, "n"), seg_25));
            } else if (J.t(((v) => J.t(v) ? (J.eq(seg_25, J.filter("string", J.filter("int", seg_25)))) : v)(((v) => J.t(v) ? !J.t(J.test("string", J.attr(ns_p_12, "n"))) : v)(J.test("sequence", J.attr(ns_p_12, "n")))))) {
              J.setattr(ns_p_12, "n", J.item(J.attr(ns_p_12, "n"), J.filter("int", seg_25)));
            } else {
              J.setattr(ns_p_12, "n", null);
            }
          }
        }
        if (J.t(J.test("mapping", J.attr(ns_p_12, "n")))) {
          _rns2_13 = J.call(J.namespace, J.kw({"chain": J.add(J.attr(_rns_8, "chain"), [refstr_10])}));
          out.push(J.str(J.call(json_schema_to_typescript_0, J.attr(ns_p_12, "n"), indent_2, indent_factor_3, _root_7, _rns2_13)));
        } else {
          out.push(J.str("any"));
        }
      }
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(schema_1, "anyOf"))) : v)(J.test("sequence", J.call(J.attr(schema_1, "get"), "anyOf"))))) {
      nsb_14 = J.call(J.namespace, J.kw({"parts": []}));
      {
        let _items2 = J.iter(J.attr(schema_1, "anyOf"));
        const _loop2 = J.loop(_items2);
        for (let _i2 = 0; _i2 < _items2.length; _i2++) {
          _loop2.index0 = _i2; const _it2 = _items2[_i2]; let br_26 = _it2;
          let t_27 = t_0;
          t_27 = J.call(json_schema_to_typescript_0, br_26, indent_2, indent_factor_3, _root_7, _rns_8);
          J.setattr(nsb_14, "parts", J.add(J.attr(nsb_14, "parts"), [J.concat("(", t_27, ")")]));
        }
      }
      out.push(J.str(J.filter("join", J.attr(nsb_14, "parts"), " | ")));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(schema_1, "oneOf"))) : v)(J.test("sequence", J.call(J.attr(schema_1, "get"), "oneOf"))))) {
      nsb_14 = J.call(J.namespace, J.kw({"parts": []}));
      {
        let _items3 = J.iter(J.attr(schema_1, "oneOf"));
        const _loop3 = J.loop(_items3);
        for (let _i3 = 0; _i3 < _items3.length; _i3++) {
          _loop3.index0 = _i3; const _it3 = _items3[_i3]; let br_28 = _it3;
          let t_29 = t_0;
          t_29 = J.call(json_schema_to_typescript_0, br_28, indent_2, indent_factor_3, _root_7, _rns_8);
          J.setattr(nsb_14, "parts", J.add(J.attr(nsb_14, "parts"), [J.concat("(", t_29, ")")]));
        }
      }
      out.push(J.str(J.filter("join", J.attr(nsb_14, "parts"), " | ")));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(schema_1, "allOf"))) : v)(J.test("sequence", J.call(J.attr(schema_1, "get"), "allOf"))))) {
      nsb_14 = J.call(J.namespace, J.kw({"parts": []}));
      {
        let _items4 = J.iter(J.attr(schema_1, "allOf"));
        const _loop4 = J.loop(_items4);
        for (let _i4 = 0; _i4 < _items4.length; _i4++) {
          _loop4.index0 = _i4; const _it4 = _items4[_i4]; let br_30 = _it4;
          let t_31 = t_0;
          t_31 = J.call(json_schema_to_typescript_0, br_30, indent_2, indent_factor_3, _root_7, _rns_8);
          J.setattr(nsb_14, "parts", J.add(J.attr(nsb_14, "parts"), [J.concat("(", t_31, ")")]));
        }
      }
      out.push(J.str(J.filter("join", J.attr(nsb_14, "parts"), " & ")));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(schema_1, "type"))) : v)(J.test("sequence", J.call(J.attr(schema_1, "get"), "type"))))) {
      nsu_15 = J.call(J.namespace, J.kw({"bits": []}));
      {
        let _items5 = J.iter(J.attr(schema_1, "type"));
        const _loop5 = J.loop(_items5);
        for (let _i5 = 0; _i5 < _items5.length; _i5++) {
          _loop5.index0 = _i5; const _it5 = _items5[_i5]; let tname_32 = _it5;
          let frag_33 = frag_0;
          let sub_o_34 = sub_o_0;
          let sub_a_35 = sub_a_0;
          if (J.t((J.eq(tname_32, "null")))) {
            frag_33 = "null";
          } else if (J.t((J.eq(tname_32, "string")))) {
            if (J.t((J.has("const", schema_1)))) {
              frag_33 = J.call(json_schema_to_typescript_0, ({"type": "string", "const": J.attr(schema_1, "const")}), indent_2, indent_factor_3, _root_7, _rns_8);
            } else if (J.t(J.call(J.attr(schema_1, "get"), "enum"))) {
              frag_33 = J.call(json_schema_to_typescript_0, ({"type": "string", "enum": J.attr(schema_1, "enum"), "format": J.call(J.attr(schema_1, "get"), "format")}), indent_2, indent_factor_3, _root_7, _rns_8);
            } else if (J.t((J.has(J.call(J.attr(schema_1, "get"), "format", ""), ["date-time", "date"])))) {
              frag_33 = "Date";
            } else {
              frag_33 = "string";
            }
          } else if (J.t((J.has(tname_32, ["number", "integer", "int", "float"])))) {
            if (J.t((J.has("const", schema_1)))) {
              frag_33 = J.call(json_schema_to_typescript_0, ({"type": tname_32, "const": J.attr(schema_1, "const")}), indent_2, indent_factor_3, _root_7, _rns_8);
            } else {
              frag_33 = J.call(json_schema_to_typescript_0, ({"type": tname_32, "enum": J.call(J.attr(schema_1, "get"), "enum")}), indent_2, indent_factor_3, _root_7, _rns_8);
            }
          } else if (J.t((J.eq(tname_32, "boolean")))) {
            if (J.t((J.has("const", schema_1)))) {
              frag_33 = J.call(json_schema_to_typescript_0, ({"type": "boolean", "const": J.attr(schema_1, "const")}), indent_2, indent_factor_3, _root_7, _rns_8);
            } else {
              frag_33 = "boolean";
            }
          } else if (J.t((J.has(tname_32, ["object", "dict"])))) {
            if (J.t((J.call(J.attr(schema_1, "get"), "additionalProperties") !== undefined))) {
              sub_o_34 = ({"type": "object", "properties": ((v) => J.t(v) ? v : ({}))(J.call(J.attr(schema_1, "get"), "properties")), "required": ((v) => J.t(v) ? v : [])(J.call(J.attr(schema_1, "get"), "required")), "additionalProperties": J.attr(schema_1, "additionalProperties")});
            } else {
              sub_o_34 = ({"type": "object", "properties": ((v) => J.t(v) ? v : ({}))(J.call(J.attr(schema_1, "get"), "properties")), "required": ((v) => J.t(v) ? v : [])(J.call(J.attr(schema_1, "get"), "required"))});
            }
            frag_33 = J.call(json_schema_to_typescript_0, sub_o_34, indent_2, indent_factor_3, _root_7, _rns_8);
          } else if (J.t((J.eq(tname_32, "array")))) {
            if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(schema_1, "prefixItems"))) : v)(J.test("sequence", J.call(J.attr(schema_1, "get"), "prefixItems"))))) {
              sub_a_35 = ({"type": "array", "prefixItems": J.attr(schema_1, "prefixItems")});
            } else if (J.t((J.has("items", schema_1)))) {
              sub_a_35 = ({"type": "array", "items": J.item(schema_1, "items")});
            } else {
              sub_a_35 = ({"type": "array"});
            }
            frag_33 = J.call(json_schema_to_typescript_0, sub_a_35, indent_2, indent_factor_3, _root_7, _rns_8);
          } else {
            frag_33 = "any";
          }
          J.setattr(nsu_15, "bits", J.add(J.attr(nsu_15, "bits"), [J.concat("(", frag_33, ")")]));
        }
      }
      out.push(J.str(J.filter("join", J.attr(nsu_15, "bits"), " | ")));
    } else {
      ty_raw_16 = J.call(J.attr(schema_1, "get"), "type");
      ty_17 = (J.t((J.eq(ty_raw_16, "dict"))) ? "object" : ty_raw_16);
      if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", J.call(J.attr(schema_1, "get"), "properties"))) : v)(((v) => J.t(v) ? (ty_17 === null) : v)((J.has("const", schema_1)))))) {
        c_18 = J.attr(schema_1, "const");
        if (J.t(J.test("string", c_18))) {
          out.push(J.str(J.concat("\"", c_18, "\"")));
        } else if (J.t(J.test("boolean", c_18))) {
          out.push(J.str((J.t(c_18) ? "true" : "false")));
        } else if (J.t(((v) => J.t(v) ? v : J.test("float", c_18))(J.test("integer", c_18)))) {
          out.push(J.str(J.filter("string", c_18)));
        } else if (J.t((c_18 === null))) {
          out.push(J.str("null"));
        } else {
          out.push(J.str("any"));
        }
      } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", J.call(J.attr(schema_1, "get"), "properties"))) : v)(((v) => J.t(v) ? (ty_17 === null) : v)(J.call(J.attr(schema_1, "get"), "enum"))))) {
        ns_19 = J.call(J.namespace, J.kw({"enum": []}));
        {
          let _items6 = J.iter(J.attr(schema_1, "enum"));
          const _loop6 = J.loop(_items6);
          for (let _i6 = 0; _i6 < _items6.length; _i6++) {
            _loop6.index0 = _i6; const _it6 = _items6[_i6]; let en_36 = _it6;
            if (J.t(J.test("string", en_36))) {
              J.setattr(ns_19, "enum", J.add(J.attr(ns_19, "enum"), [J.concat("\"", en_36, "\"")]));
            } else {
              J.setattr(ns_19, "enum", J.add(J.attr(ns_19, "enum"), [J.filter("string", en_36)]));
            }
          }
        }
        out.push(J.str(J.filter("join", J.attr(ns_19, "enum"), " | ")));
      } else if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? J.test("mapping", J.call(J.attr(schema_1, "get"), "properties")) : v)((ty_17 === null)))((J.eq(ty_17, "object"))))) {
        out.push(J.str("{\n"));
        ns_19 = J.call(J.namespace, J.kw({"pairs": []}));
        {
          let _items7 = J.iter(J.call(J.attr(J.call(J.attr(schema_1, "get"), "properties", ({})), "items")));
          const _loop7 = J.loop(_items7);
          for (let _i7 = 0; _i7 < _items7.length; _i7++) {
            _loop7.index0 = _i7; const _it7 = _items7[_i7]; let [k_37, v_38] = J.unpack(_it7, 2);
            J.setattr(ns_19, "pairs", J.add(J.attr(ns_19, "pairs"), [[k_37, v_38]]));
          }
        }
        if (J.t((J.call(J.attr(schema_1, "get"), "additionalProperties") !== undefined))) {
          if (J.t((J.eq(J.attr(schema_1, "additionalProperties"), true)))) {
            J.setattr(ns_19, "pairs", J.add(J.attr(ns_19, "pairs"), [["[key: string]", ({"type": "any"})]]));
          } else if (J.t(J.test("mapping", J.attr(schema_1, "additionalProperties")))) {
            J.setattr(ns_19, "pairs", J.add(J.attr(ns_19, "pairs"), [["[key: string]", J.attr(schema_1, "additionalProperties")]]));
          }
        }
        props_20 = J.attr(ns_19, "pairs");
        required_21 = J.add(J.call(J.attr(schema_1, "get"), "required", []), ["[key: string]"]);
        {
          let _items8 = J.iter(props_20);
          const _loop8 = J.loop(_items8);
          for (let _i8 = 0; _i8 < _items8.length; _i8++) {
            _loop8.index0 = _i8; const _it8 = _items8[_i8]; let [key_39, val_40] = J.unpack(_it8, 2);
            let type_str_41 = type_str_0;
            let default_42 = default_0;
            if (J.t(J.test("string", J.call(J.attr(val_40, "get"), "description")))) {
              {
                let _items9 = J.iter(J.call(J.attr(J.item(val_40, "description"), "split"), "\n"));
                const _loop9 = J.loop(_items9);
                for (let _i9 = 0; _i9 < _items9.length; _i9++) {
                  _loop9.index0 = _i9; const _it9 = _items9[_i9]; let line_43 = _it9;
                  if (J.t(J.call(J.attr(line_43, "strip")))) {
                    out.push(J.str(J.add(J.add(J.add(indent_2, "// "), line_43), "\n")));
                  }
                }
              }
            }
            {
              let _items10 = J.iter(J.call(J.attr(val_40, "items")));
              _items10 = _items10.filter(_it10 => { let [add_key_44, add_val_45] = J.unpack(_it10, 2); return J.t(((v) => J.t(v) ? !J.t((add_val_45 === null)) : v)((J.has(add_key_44, ADDITIONAL_JSON_KEYS_9)))); });
              const _loop10 = J.loop(_items10);
              for (let _i10 = 0; _i10 < _items10.length; _i10++) {
                _loop10.index0 = _i10; const _it10 = _items10[_i10]; let [add_key_44, add_val_45] = J.unpack(_it10, 2);
                if (J.t(J.test("string", add_val_45))) {
                  out.push(J.str(J.add(J.add(J.add(J.add(J.add(J.add(indent_2, "// "), add_key_44), ": \""), add_val_45), "\""), "\n")));
                } else {
                  out.push(J.str(J.add(J.add(J.add(indent_2, "// "), add_key_44), J.concat(": ", add_val_45, "\n"))));
                }
              }
            }
            type_str_41 = J.call(json_schema_to_typescript_0, val_40, J.add(indent_2, J.mul(" ", indent_factor_3)), indent_factor_3, _root_7, _rns_8);
            out.push(J.str(J.add(J.add(J.add(J.add(J.add(indent_2, key_39), (J.t((J.has(key_39, required_21))) ? "" : "?")), ": "), type_str_41), ",")));
            if (J.t(((v) => J.t(v) ? v : (J.has("defalut_value", val_40)))((J.has("default", val_40))))) {
              default_42 = J.call(J.attr(val_40, "get"), "default", J.call(J.attr(val_40, "get"), "defalut_value"));
              if (J.t(J.test("string", default_42))) {
                out.push(J.str(J.add(J.add(" // default: \"", default_42), "\"")));
              } else {
                out.push(J.str(J.concat(" // default: ", J.filter("string", default_42))));
              }
            }
            out.push(J.str("\n"));
          }
        }
        out.push(J.str(J.add(J.slice(indent_2, undefined, J.neg(2), undefined), "}")));
      } else if (J.t((J.eq(ty_17, "string")))) {
        if (J.t((J.has("const", schema_1)))) {
          if (J.t(J.test("string", J.attr(schema_1, "const")))) {
            out.push(J.str(J.concat("\"", J.attr(schema_1, "const"), "\"")));
          } else if (J.t(J.test("boolean", J.attr(schema_1, "const")))) {
            out.push(J.str((J.t(J.attr(schema_1, "const")) ? "true" : "false")));
          } else if (J.t(((v) => J.t(v) ? v : J.test("float", J.attr(schema_1, "const")))(J.test("integer", J.attr(schema_1, "const"))))) {
            out.push(J.str(J.filter("string", J.attr(schema_1, "const"))));
          } else if (J.t((J.attr(schema_1, "const") === null))) {
            out.push(J.str("null"));
          } else {
            out.push(J.str("any"));
          }
        } else if (J.t(J.call(J.attr(schema_1, "get"), "enum"))) {
          ns_19 = J.call(J.namespace, J.kw({"enum": []}));
          {
            let _items11 = J.iter(J.item(schema_1, "enum"));
            _items11 = _items11.filter(_it11 => { let en_46 = _it11; return J.t(J.test("string", en_46)); });
            const _loop11 = J.loop(_items11);
            for (let _i11 = 0; _i11 < _items11.length; _i11++) {
              _loop11.index0 = _i11; const _it11 = _items11[_i11]; let en_46 = _it11;
              J.setattr(ns_19, "enum", J.add(J.attr(ns_19, "enum"), [J.concat("\"", en_46, "\"")]));
            }
          }
          out.push(J.str(J.filter("join", J.attr(ns_19, "enum"), " | ")));
        } else if (J.t((J.has(J.call(J.attr(schema_1, "get"), "format", ""), ["date-time", "date"])))) {
          out.push(J.str("Date"));
        } else {
          out.push(J.str("string"));
        }
      } else if (J.t((J.has(((v) => J.t(v) ? v : "")(ty_17), ["number", "integer", "int", "float"])))) {
        if (J.t((J.has("const", schema_1)))) {
          if (J.t(J.test("string", J.attr(schema_1, "const")))) {
            out.push(J.str(J.concat("\"", J.attr(schema_1, "const"), "\"")));
          } else if (J.t(J.test("boolean", J.attr(schema_1, "const")))) {
            out.push(J.str((J.t(J.attr(schema_1, "const")) ? "true" : "false")));
          } else if (J.t(((v) => J.t(v) ? v : J.test("float", J.attr(schema_1, "const")))(J.test("integer", J.attr(schema_1, "const"))))) {
            out.push(J.str(J.filter("string", J.attr(schema_1, "const"))));
          } else if (J.t((J.attr(schema_1, "const") === null))) {
            out.push(J.str("null"));
          } else {
            out.push(J.str("any"));
          }
        } else if (J.t(J.call(J.attr(schema_1, "get"), "enum"))) {
          out.push(J.str(J.filter("join", J.attr(schema_1, "enum"), " | ")));
        } else if (J.t((J.has(ty_17, ["integer", "int"])))) {
          out.push(J.str("integer"));
        } else {
          out.push(J.str("number"));
        }
      } else if (J.t((J.eq(ty_17, "boolean")))) {
        if (J.t(((v) => J.t(v) ? J.test("boolean", J.attr(schema_1, "const")) : v)((J.has("const", schema_1))))) {
          out.push(J.str((J.t(J.attr(schema_1, "const")) ? "true" : "false")));
        } else {
          out.push(J.str("boolean"));
        }
      } else if (J.t((J.eq(ty_17, "null")))) {
        out.push(J.str("null"));
      } else if (J.t((J.eq(ty_17, "array")))) {
        if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(schema_1, "prefixItems"))) : v)(J.test("sequence", J.call(J.attr(schema_1, "get"), "prefixItems"))))) {
          nst_22 = J.call(J.namespace, J.kw({"bits": []}));
          {
            let _items12 = J.iter(J.attr(schema_1, "prefixItems"));
            const _loop12 = J.loop(_items12);
            for (let _i12 = 0; _i12 < _items12.length; _i12++) {
              _loop12.index0 = _i12; const _it12 = _items12[_i12]; let ps_47 = _it12;
              J.setattr(nst_22, "bits", J.add(J.attr(nst_22, "bits"), [J.call(json_schema_to_typescript_0, ps_47, indent_2, indent_factor_3, _root_7, _rns_8)]));
            }
          }
          out.push(J.str(J.concat("[", J.filter("join", J.attr(nst_22, "bits"), ", "), "]")));
        } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", J.call(J.attr(schema_1, "get"), "items"))) : v)(((v) => J.t(v) ? !J.t(J.test("string", J.call(J.attr(schema_1, "get"), "items"))) : v)(J.test("sequence", J.call(J.attr(schema_1, "get"), "items")))))) {
          nst_22 = J.call(J.namespace, J.kw({"bits": []}));
          {
            let _items13 = J.iter(J.item(schema_1, "items"));
            const _loop13 = J.loop(_items13);
            for (let _i13 = 0; _i13 < _items13.length; _i13++) {
              _loop13.index0 = _i13; const _it13 = _items13[_i13]; let ps_48 = _it13;
              J.setattr(nst_22, "bits", J.add(J.attr(nst_22, "bits"), [J.call(json_schema_to_typescript_0, ps_48, indent_2, indent_factor_3, _root_7, _rns_8)]));
            }
          }
          out.push(J.str(J.concat("[", J.filter("join", J.attr(nst_22, "bits"), ", "), "]")));
        } else if (J.t(J.test("mapping", J.call(J.attr(schema_1, "get"), "items")))) {
          el_23 = J.call(json_schema_to_typescript_0, J.item(schema_1, "items"), indent_2, indent_factor_3, _root_7, _rns_8);
          out.push(J.str(J.concat("(", el_23, ")[]")));
        } else {
          out.push(J.str("Array<any>"));
        }
      } else if (J.t(J.test("mapping", J.call(J.attr(schema_1, "get"), "not")))) {
        out.push(J.str("unknown"));
      } else {
        out.push(J.str("any"));
      }
    }
    return out.join("");
  };
  render_tool_namespace_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_51 = k.caller;
    let namespace_name_49 = p.length > 0 ? p[0] : "namespace_name" in k ? k["namespace_name"] : undefined;
    let tools_50 = p.length > 1 ? p[1] : "tools" in k ? k["tools"] : undefined;
    let ns_52 = ns_0;
    ns_52 = J.call(J.namespace, J.kw({"sections": [J.concat("namespace ", namespace_name_49, " {")]}));
    {
      let _items14 = J.iter(tools_50);
      const _loop14 = J.loop(_items14);
      for (let _i14 = 0; _i14 < _items14.length; _i14++) {
        _loop14.index0 = _i14; const _it14 = _items14[_i14]; let tool_53 = _it14;
        let ns_tool_54 = ns_tool_0;
        let main_body_55 = main_body_0;
        let params_56 = params_0;
        let param_type_57 = param_type_0;
        let return_params_58 = return_params_0;
        let return_type_59 = return_type_0;
        ns_tool_54 = J.call(J.namespace, J.kw({"content_lines": []}));
        if (J.t(J.call(J.attr(tool_53, "get"), "description"))) {
          {
            let _items15 = J.iter(J.call(J.attr(J.item(tool_53, "description"), "split"), "\n"));
            const _loop15 = J.loop(_items15);
            for (let _i15 = 0; _i15 < _items15.length; _i15++) {
              _loop15.index0 = _i15; const _it15 = _items15[_i15]; let line_60 = _it15;
              if (J.t(J.call(J.attr(line_60, "strip")))) {
                J.setattr(ns_tool_54, "content_lines", J.add(J.attr(ns_tool_54, "content_lines"), [J.concat("// ", line_60)]));
              }
            }
          }
        }
        main_body_55 = "";
        params_56 = J.call(J.attr(tool_53, "get"), "parameters");
        if (J.t(((v) => J.t(v) ? J.call(J.attr(params_56, "get"), "properties") : v)(params_56))) {
          param_type_57 = J.call(json_schema_to_typescript_0, params_56, "  ");
          main_body_55 = J.concat("type ", J.attr(tool_53, "name"), " = (_: ", param_type_57, ") => ");
        } else {
          main_body_55 = J.concat("type ", J.attr(tool_53, "name"), " = () => ");
        }
        return_params_58 = J.call(J.attr(tool_53, "get"), "return_parameters");
        if (J.t(((v) => J.t(v) ? J.call(J.attr(return_params_58, "get"), "properties") : v)(return_params_58))) {
          return_type_59 = J.call(json_schema_to_typescript_0, return_params_58, "  ");
          main_body_55 = J.concat(main_body_55, return_type_59);
        } else {
          main_body_55 = J.concat(main_body_55, "any");
        }
        main_body_55 = J.concat(main_body_55, ";\n");
        J.setattr(ns_tool_54, "content_lines", J.add(J.attr(ns_tool_54, "content_lines"), [main_body_55]));
        J.setattr(ns_52, "sections", J.add(J.attr(ns_52, "sections"), [J.filter("join", J.attr(ns_tool_54, "content_lines"), "\n")]));
      }
    }
    J.setattr(ns_52, "sections", J.add(J.attr(ns_52, "sections"), [J.concat("} // namespace ", namespace_name_49)]));
    out.push(J.str(J.filter("join", J.attr(ns_52, "sections"), "\n")));
    return out.join("");
  };
  align_json_order_to_schema_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_63 = k.caller;
    let json_obj_61 = p.length > 0 ? p[0] : "json_obj" in k ? k["json_obj"] : undefined;
    let json_schema_62 = p.length > 1 ? p[1] : "json_schema" in k ? k["json_schema"] : undefined;
    let ns_64 = ns_0;
    let key_set_65 = key_set_0;
    let properties_66 = properties_0;
    let new_obj_67 = new_obj_0;
    let ns_new_obj_68 = ns_new_obj_0;
    let item_schema_69 = item_schema_0;
    ns_64 = J.call(J.namespace, J.kw({"result": null, "kv_list": []}));
    if (J.t(((v) => J.t(v) ? (!J.has("type", json_schema_62)) : v)(((v) => J.t(v) ? (J.gt(J.filter("length", J.attr(json_schema_62, "anyOf")), 0)) : v)(((v) => J.t(v) ? !J.t(J.test("string", J.attr(json_schema_62, "anyOf"))) : v)(J.test("sequence", J.call(J.attr(json_schema_62, "get"), "anyOf"))))))) {
      out.push(J.str(J.call(align_json_order_to_schema_0, json_obj_61, J.item(J.attr(json_schema_62, "anyOf"), 0))));
    } else if (J.t(((v) => J.t(v) ? (!J.has("type", json_schema_62)) : v)(((v) => J.t(v) ? (J.gt(J.filter("length", J.attr(json_schema_62, "oneOf")), 0)) : v)(((v) => J.t(v) ? !J.t(J.test("string", J.attr(json_schema_62, "oneOf"))) : v)(J.test("sequence", J.call(J.attr(json_schema_62, "get"), "oneOf"))))))) {
      out.push(J.str(J.call(align_json_order_to_schema_0, json_obj_61, J.item(J.attr(json_schema_62, "oneOf"), 0))));
    } else if (J.t((!J.has("type", json_schema_62)))) {
      if (J.t(((v) => J.t(v) ? v : J.test("boolean", json_obj_61))(J.test("string", json_obj_61)))) {
        J.setattr(ns_64, "result", J.filter("tojson", json_obj_61, J.kw({"ensure_ascii": false})));
      } else {
        J.setattr(ns_64, "result", json_obj_61);
      }
    } else if (J.t((J.has(J.call(J.attr(json_schema_62, "get"), "type"), ["object", "dict"])))) {
      key_set_65 = (J.t(J.test("mapping", json_obj_61)) ? J.call(J.attr(json_obj_61, "keys")) : []);
      properties_66 = J.call(J.attr(json_schema_62, "get"), "properties", ({}));
      {
        let _items16 = J.iter(J.call(J.attr(properties_66, "items")));
        const _loop16 = J.loop(_items16);
        for (let _i16 = 0; _i16 < _items16.length; _i16++) {
          _loop16.index0 = _i16; const _it16 = _items16[_i16]; let [key_70, prop_schema_71] = J.unpack(_it16, 2);
          let item_72 = item_0;
          let aligned_item_73 = aligned_item_0;
          if (J.t((J.has(key_70, key_set_65)))) {
            item_72 = J.item(json_obj_61, key_70);
            if (J.t(((v) => J.t(v) ? v : (J.eq(J.call(J.attr(prop_schema_71, "get"), "type"), "array")))(J.test("mapping", item_72)))) {
              aligned_item_73 = J.call(align_json_order_to_schema_0, item_72, prop_schema_71);
            } else if (J.t(((v) => J.t(v) ? v : J.test("boolean", item_72))(J.test("string", item_72)))) {
              aligned_item_73 = J.filter("tojson", item_72, J.kw({"ensure_ascii": false}));
            } else {
              aligned_item_73 = item_72;
            }
            J.setattr(ns_64, "kv_list", J.add(J.attr(ns_64, "kv_list"), [[key_70, aligned_item_73]]));
          }
        }
      }
      new_obj_67 = J.attr(ns_64, "kv_list");
      out.push(J.str("{"));
      ns_new_obj_68 = J.call(J.namespace, J.kw({"result": []}));
      {
        let _items17 = J.iter(new_obj_67);
        const _loop17 = J.loop(_items17);
        for (let _i17 = 0; _i17 < _items17.length; _i17++) {
          _loop17.index0 = _i17; const _it17 = _items17[_i17]; let [key_74, val_75] = J.unpack(_it17, 2);
          J.setattr(ns_new_obj_68, "result", J.add(J.attr(ns_new_obj_68, "result"), [J.concat("\"", key_74, "\": ", val_75)]));
        }
      }
      out.push(J.str(J.filter("join", J.attr(ns_new_obj_68, "result"), ", ")), J.str("}"));
    } else if (J.t((J.eq(J.call(J.attr(json_schema_62, "get"), "type"), "array")))) {
      if (J.t(((v) => J.t(v) ? !J.t(J.test("string", json_obj_61)) : v)(J.test("iterable", json_obj_61)))) {
        item_schema_69 = J.call(J.attr(json_schema_62, "get"), "items", ({}));
        J.setattr(ns_64, "result", []);
        {
          let _items18 = J.iter(json_obj_61);
          const _loop18 = J.loop(_items18);
          for (let _i18 = 0; _i18 < _items18.length; _i18++) {
            _loop18.index0 = _i18; const _it18 = _items18[_i18]; let item_76 = _it18;
            J.setattr(ns_64, "result", J.add(J.attr(ns_64, "result"), [J.call(align_json_order_to_schema_0, item_76, item_schema_69)]));
          }
        }
        out.push(J.str("["), J.str(J.filter("join", J.attr(ns_64, "result"), ", ")), J.str("]"));
      } else {
        if (J.t(((v) => J.t(v) ? v : J.test("boolean", json_obj_61))(J.test("string", json_obj_61)))) {
          out.push(J.str(J.filter("tojson", json_obj_61, J.kw({"ensure_ascii": false}))));
        } else {
          out.push(J.str(json_obj_61));
        }
      }
    } else {
      if (J.t(((v) => J.t(v) ? v : J.test("boolean", json_obj_61))(J.test("string", json_obj_61)))) {
        out.push(J.str(J.filter("tojson", json_obj_61, J.kw({"ensure_ascii": false}))));
      } else {
        out.push(J.str(json_obj_61));
      }
    }
    return out.join("");
  };
  render_examples_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_78 = k.caller;
    let functions_77 = p.length > 0 ? p[0] : "functions" in k ? k["functions"] : undefined;
    let ns_prompt_79 = ns_prompt_0;
    let indent_80 = indent_0;
    ns_prompt_79 = J.call(J.namespace, J.kw({"prompt": "\n\n"}));
    indent_80 = "  ";
    if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", J.filter("list", J.filter("selectattr", functions_77, "few_shot_examples"))), 0)) : v)((J.gt(J.filter("length", functions_77), 0))))) {
      J.setattr(ns_prompt_79, "prompt", J.add(J.attr(ns_prompt_79, "prompt"), "//Examples:"));
      {
        let _items19 = J.iter(functions_77);
        const _loop19 = J.loop(_items19);
        for (let _i19 = 0; _i19 < _items19.length; _i19++) {
          _loop19.index0 = _i19; const _it19 = _items19[_i19]; let function_81 = _it19;
          if (J.t(J.attr(function_81, "few_shot_examples"))) {
            {
              let _items20 = J.iter(J.attr(function_81, "few_shot_examples"));
              const _loop20 = J.loop(_items20);
              for (let _i20 = 0; _i20 < _items20.length; _i20++) {
                _loop20.index0 = _i20; const _it20 = _items20[_i20]; let example_82 = _it20;
                let params_83 = params_0;
                let call_84 = call_0;
                if (J.t(((v) => J.t(v) ? (J.attr(J.attr(function_81, "parameters"), "properties") !== undefined) : v)((J.attr(function_81, "parameters") !== undefined)))) {
                  params_83 = J.call(align_json_order_to_schema_0, J.item(example_82, "params"), J.item(function_81, "parameters"));
                } else {
                  params_83 = J.filter("tojson", J.item(example_82, "params"), J.kw({"ensure_ascii": false}));
                }
                call_84 = J.concat("{\"name\": \"", J.item(function_81, "name"), "\", \"arguments\": ", params_83, "}");
                J.setattr(ns_prompt_79, "prompt", J.add(J.add(J.add(J.add(J.attr(ns_prompt_79, "prompt"), "\n//"), indent_80), J.filter("tojson", J.attr(example_82, "request"), J.kw({"ensure_ascii": false}))), J.concat(" -> ", call_84)));
              }
            }
          }
        }
      }
    }
    out.push(J.str(J.attr(ns_prompt_79, "prompt")));
    return out.join("");
  };
  render_role_message_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_88 = k.caller;
    let message_85 = p.length > 0 ? p[0] : "message" in k ? k["message"] : undefined;
    let role_86 = p.length > 1 ? p[1] : "role" in k ? k["role"] : null;
    let add_message_sep_token_87 = p.length > 2 ? p[2] : "add_message_sep_token" in k ? k["add_message_sep_token"] : true;
    let message_content_89 = message_content_0;
    let ns_embed_result_90 = ns_embed_result_0;
    let message_final_content_91 = message_final_content_0;
    if (J.t(!J.t(role_86))) {
      role_86 = J.item(message_85, "role");
    }
    message_content_89 = (J.t(!J.t((J.item(message_85, "content") === null))) ? J.item(message_85, "content") : "");
    if (J.t(!J.t(J.test("string", message_content_89)))) {
      message_content_89 = J.filter("tojson", message_content_89, J.kw({"ensure_ascii": false}));
    }
    if (J.t(J.call(J.attr(message_85, "get"), "embed_files", []))) {
      ns_embed_result_90 = J.call(J.namespace, J.kw({"result_text": message_content_89}));
      {
        let _items21 = J.iter(J.slice(J.attr(message_85, "embed_files"), undefined, undefined, J.neg(1)));
        const _loop21 = J.loop(_items21);
        for (let _i21 = 0; _i21 < _items21.length; _i21++) {
          _loop21.index0 = _i21; const _it21 = _items21[_i21]; let f_92 = _it21;
          let tokenized_93 = tokenized_0;
          let placeholder_94 = placeholder_0;
          tokenized_93 = J.concat(J.attr(add_tokens_0, "file_start"), J.concat("{\"id\": ", J.filter("tojson", J.filter("string", J.attr(f_92, "id")), J.kw({"ensure_ascii": false})), ", \"name\": ", J.filter("tojson", J.filter("string", J.attr(f_92, "name")), J.kw({"ensure_ascii": false})), ", \"type\": ", J.filter("tojson", J.filter("string", J.attr(f_92, "type")), J.kw({"ensure_ascii": false})), "}"), (J.t((!J.eq(J.attr(f_92, "type"), "doc"))) ? J.item(add_tokens_0, J.attr(f_92, "type")) : J.filter("default", J.attr(f_92, "content"), "")), J.attr(add_tokens_0, "file_end"));
          placeholder_94 = J.concat("<file_placeholder_", J.attr(f_92, "id"), ">");
          if (J.t(((v) => J.t(v) ? (J.has(placeholder_94, J.attr(ns_embed_result_90, "result_text"))) : v)(J.call(J.attr(message_85, "get"), "file_placeholders", false)))) {
            J.setattr(ns_embed_result_90, "result_text", J.filter("replace", J.attr(ns_embed_result_90, "result_text"), placeholder_94, tokenized_93));
          } else {
            J.setattr(ns_embed_result_90, "result_text", J.add(tokenized_93, J.attr(ns_embed_result_90, "result_text")));
          }
        }
      }
      message_final_content_91 = J.attr(ns_embed_result_90, "result_text");
    } else {
      message_final_content_91 = message_content_89;
    }
    out.push(J.str(J.add(J.add(J.add(role_86, (J.t(role_86) ? J.attr(add_tokens_0, "role_sep") : "")), message_final_content_91), (J.t(add_message_sep_token_87) ? J.attr(add_tokens_0, "message_sep") : ""))));
    return out.join("");
  };
  render_function_descriptions_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_96 = k.caller;
    let message_95 = p.length > 0 ? p[0] : "message" in k ? k["message"] : undefined;
    let function_ids_97 = function_ids_0;
    let ns_current_tools_98 = ns_current_tools_0;
    let content_99 = content_0;
    if (J.t((!J.has("function_descriptions", message_95)))) {
      out.push(J.str(J.call(J.raise_exception, "no 'function_descriptions' field provided for function description role!!!")));
    }
    function_ids_97 = J.item(message_95, "function_descriptions");
    ns_current_tools_98 = J.call(J.namespace, J.kw({"tools": []}));
    {
      let _items22 = J.iter(function_ids_97);
      const _loop22 = J.loop(_items22);
      for (let _i22 = 0; _i22 < _items22.length; _i22++) {
        _loop22.index0 = _i22; const _it22 = _items22[_i22]; let idx_100 = _it22;
        let ns_lookup_101 = ns_lookup_0;
        ns_lookup_101 = J.call(J.namespace, J.kw({"found": null}));
        {
          let _items23 = J.iter(FUNCTION_ID2DESCRIPTION_PAIRS_0);
          const _loop23 = J.loop(_items23);
          for (let _i23 = 0; _i23 < _items23.length; _i23++) {
            _loop23.index0 = _i23; const _it23 = _items23[_i23]; let [_k_102, _v_103] = J.unpack(_it23, 2);
            if (J.t((J.eq(_k_102, idx_100)))) {
              J.setattr(ns_lookup_101, "found", _v_103);
            }
          }
        }
        J.setattr(ns_current_tools_98, "tools", J.add(J.attr(ns_current_tools_98, "tools"), [J.attr(ns_lookup_101, "found")]));
      }
    }
    content_99 = J.add(J.call(render_tool_namespace_0, "functions", J.attr(ns_current_tools_98, "tools")), J.call(render_examples_0, J.attr(ns_current_tools_98, "tools")));
    out.push(J.str(J.call(render_role_message_0, ({"role": "function descriptions", "content": content_99}))));
    return out.join("");
  };
  render_gcml_parameter_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_106 = k.caller;
    let name_104 = p.length > 0 ? p[0] : "name" in k ? k["name"] : undefined;
    let value_105 = p.length > 1 ? p[1] : "value" in k ? k["value"] : undefined;
    if (J.t(J.test("string", value_105))) {
      out.push(J.str(J.concat("<\uff5cGCML\uff5cparameter name=\"", name_104, "\" string=\"true\">", value_105, "</\uff5cGCML\uff5cparameter>")));
    } else {
      out.push(J.str(J.concat("<\uff5cGCML\uff5cparameter name=\"", name_104, "\" string=\"false\">", J.filter("tojson", value_105, J.kw({"ensure_ascii": false})), "</\uff5cGCML\uff5cparameter>")));
    }
    return out.join("");
  };
  render_gcml_invoke_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_108 = k.caller;
    let call_107 = p.length > 0 ? p[0] : "call" in k ? k["call"] : undefined;
    let inner_109 = inner_0;
    let args_110 = args_0;
    let ns_params_111 = ns_params_0;
    inner_109 = call_107;
    if (J.t(J.attr(inner_109, "function"))) {
      inner_109 = J.attr(inner_109, "function");
    }
    args_110 = J.call(J.attr(inner_109, "get"), "arguments", ({}));
    if (J.t(J.test("string", args_110))) {
      out.push(J.str(J.call(J.raise_exception, "v5: function call arguments must be a dict (got string). Parse JSON before passing to chat_template.")));
    }
    out.push(J.str(J.concat("<\uff5cGCML\uff5cinvoke name=\"", J.item(inner_109, "name"), "\">\n")));
    if (J.t(args_110)) {
      ns_params_111 = J.call(J.namespace, J.kw({"lines": []}));
      {
        let _items24 = J.iter(J.call(J.attr(args_110, "items")));
        const _loop24 = J.loop(_items24);
        for (let _i24 = 0; _i24 < _items24.length; _i24++) {
          _loop24.index0 = _i24; const _it24 = _items24[_i24]; let [k_112, v_113] = J.unpack(_it24, 2);
          J.setattr(ns_params_111, "lines", J.add(J.attr(ns_params_111, "lines"), [J.call(render_gcml_parameter_0, k_112, v_113)]));
        }
      }
      out.push(J.str(J.filter("join", J.attr(ns_params_111, "lines"), "\n")), J.str("\n"));
    }
    out.push(J.str("</\uff5cGCML\uff5cinvoke>"));
    return out.join("");
  };
  render_gcml_tool_calls_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_115 = k.caller;
    let calls_114 = p.length > 0 ? p[0] : "calls" in k ? k["calls"] : undefined;
    let ns_inv_116 = ns_inv_0;
    ns_inv_116 = J.call(J.namespace, J.kw({"blocks": []}));
    {
      let _items25 = J.iter(calls_114);
      const _loop25 = J.loop(_items25);
      for (let _i25 = 0; _i25 < _items25.length; _i25++) {
        _loop25.index0 = _i25; const _it25 = _items25[_i25]; let call_117 = _it25;
        J.setattr(ns_inv_116, "blocks", J.add(J.attr(ns_inv_116, "blocks"), [J.call(render_gcml_invoke_0, call_117)]));
      }
    }
    out.push(J.str("<\uff5cGCML\uff5ctool_calls>\n"), J.str(J.filter("join", J.attr(ns_inv_116, "blocks"), "\n")), J.str("\n</\uff5cGCML\uff5ctool_calls>"));
    return out.join("");
  };
  render_function_response_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_120 = k.caller;
    let name_118 = p.length > 0 ? p[0] : "name" in k ? k["name"] : undefined;
    let item_119 = p.length > 1 ? p[1] : "item" in k ? k["item"] : undefined;
    let ns_strip_121 = ns_strip_0;
    let ns_body_122 = ns_body_0;
    let body_123 = body_0;
    if (J.t(J.test("mapping", item_119))) {
      ns_strip_121 = J.call(J.namespace, J.kw({"pairs": []}));
      {
        let _items26 = J.iter(J.call(J.attr(item_119, "items")));
        const _loop26 = J.loop(_items26);
        for (let _i26 = 0; _i26 < _items26.length; _i26++) {
          _loop26.index0 = _i26; const _it26 = _items26[_i26]; let [k_124, v_125] = J.unpack(_it26, 2);
          if (J.t((!J.eq(k_124, "id")))) {
            J.setattr(ns_strip_121, "pairs", J.add(J.attr(ns_strip_121, "pairs"), [[k_124, v_125]]));
          }
        }
      }
      ns_body_122 = J.call(J.namespace, J.kw({"parts": []}));
      {
        let _items27 = J.iter(J.attr(ns_strip_121, "pairs"));
        const _loop27 = J.loop(_items27);
        for (let _i27 = 0; _i27 < _items27.length; _i27++) {
          _loop27.index0 = _i27; const _it27 = _items27[_i27]; let [k_126, v_127] = J.unpack(_it27, 2);
          J.setattr(ns_body_122, "parts", J.add(J.attr(ns_body_122, "parts"), [J.concat("\"", k_126, "\": ", J.filter("tojson", v_127, J.kw({"ensure_ascii": false})))]));
        }
      }
      body_123 = J.concat("{", J.filter("join", J.attr(ns_body_122, "parts"), ", "), "}");
    } else if (J.t(J.test("string", item_119))) {
      body_123 = item_119;
    } else {
      body_123 = J.filter("tojson", item_119, J.kw({"ensure_ascii": false}));
    }
    out.push(J.str(J.concat("<function_response name=\"", name_118, "\">", body_123, "</function_response>")));
    return out.join("");
  };
  render_function_responses_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_131 = k.caller;
    let content_128 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    let names_129 = p.length > 1 ? p[1] : "names" in k ? k["names"] : undefined;
    let groups_130 = p.length > 2 ? p[2] : "groups" in k ? k["groups"] : undefined;
    let items_132 = items_0;
    let ns_resp_133 = ns_resp_0;
    if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_128)) : v)(((v) => J.t(v) ? !J.t(J.test("string", content_128)) : v)(J.test("iterable", content_128))))) {
      items_132 = content_128;
    } else if (J.t((content_128 === null))) {
      items_132 = [];
    } else {
      items_132 = [content_128];
    }
    if (J.t((!J.eq(J.filter("length", items_132), J.filter("length", names_129))))) {
      out.push(J.str(J.call(J.raise_exception, J.concat("FR items count ", J.filter("length", items_132), " != preceding tool calls count ", J.filter("length", names_129)))));
    }
    ns_resp_133 = J.call(J.namespace, J.kw({"blocks": [], "offset": 0}));
    {
      let _items28 = J.iter(groups_130);
      const _loop28 = J.loop(_items28);
      for (let _i28 = 0; _i28 < _items28.length; _i28++) {
        _loop28.index0 = _i28; const _it28 = _items28[_i28]; let group_134 = _it28;
        let ns_group_135 = ns_group_0;
        ns_group_135 = J.call(J.namespace, J.kw({"blocks": []}));
        {
          let _items29 = J.iter(J.call(J.range, J.attr(ns_resp_133, "offset"), J.attr(group_134, "end")));
          const _loop29 = J.loop(_items29);
          for (let _i29 = 0; _i29 < _items29.length; _i29++) {
            _loop29.index0 = _i29; const _it29 = _items29[_i29]; let idx_136 = _it29;
            J.setattr(ns_group_135, "blocks", J.add(J.attr(ns_group_135, "blocks"), [J.call(render_function_response_0, J.item(names_129, idx_136), J.item(items_132, idx_136))]));
          }
        }
        J.setattr(ns_resp_133, "blocks", J.add(J.attr(ns_resp_133, "blocks"), [J.call(render_role_message_0, ({"role": "", "content": J.filter("join", J.attr(ns_group_135, "blocks"), "\n"), "embed_files": J.call(J.attr(J.attr(group_134, "message"), "get"), "embed_files", []), "file_placeholders": J.call(J.attr(J.attr(group_134, "message"), "get"), "file_placeholders", false)}), J.kw({"add_message_sep_token": false}))]));
        J.setattr(ns_resp_133, "offset", J.attr(group_134, "end"));
      }
    }
    out.push(J.str(J.filter("join", J.attr(ns_resp_133, "blocks"), "\n")));
    return out.join("");
  };
  add_tokens_0 = J.call(J.namespace, J.kw({"role_sep": "<|role_sep|>\n", "message_sep": "<|message_sep|>\n\n", "file_start": "<|file|>", "file_end": "<|/file|>", "image": "[image_token]", "audio": "[audio_token]", "video": "[video_image_token]", "video_audio": "[video_image_token][video_audio_token]"}));
  if (J.t(tools_0)) {
    ns_0 = J.call(J.namespace, J.kw({"id2desc_tools_pairs": [], "name2desc_tools_pairs": [], "id_keys": [], "name_keys": []}));
    {
      let _items30 = J.iter(tools_0);
      const _loop30 = J.loop(_items30);
      for (let _i30 = 0; _i30 < _items30.length; _i30++) {
        _loop30.index0 = _i30; const _it30 = _items30[_i30]; let item_137 = _it30;
        let id_key_138 = id_key_0;
        let name_key_139 = name_key_0;
        item_137 = (J.t((J.has("function", item_137))) ? J.item(item_137, "function") : item_137);
        id_key_138 = (J.t((J.attr(item_137, "id") !== undefined)) ? J.attr(item_137, "id") : J.attr(item_137, "name"));
        name_key_139 = J.attr(item_137, "name");
        J.setattr(ns_0, "id2desc_tools_pairs", J.add(J.attr(ns_0, "id2desc_tools_pairs"), [[id_key_138, item_137]]));
        J.setattr(ns_0, "name2desc_tools_pairs", J.add(J.attr(ns_0, "name2desc_tools_pairs"), [[name_key_139, item_137]]));
        if (J.t((!J.has(id_key_138, J.attr(ns_0, "id_keys"))))) {
          J.setattr(ns_0, "id_keys", J.add(J.attr(ns_0, "id_keys"), [id_key_138]));
        }
        if (J.t((!J.has(name_key_139, J.attr(ns_0, "name_keys"))))) {
          J.setattr(ns_0, "name_keys", J.add(J.attr(ns_0, "name_keys"), [name_key_139]));
        }
      }
    }
    FUNCTION_ID2DESCRIPTION_PAIRS_0 = J.attr(ns_0, "id2desc_tools_pairs");
    FUNCTION_ID_KEYS_0 = J.attr(ns_0, "id_keys");
    FUNCTION_NAME_KEYS_0 = J.attr(ns_0, "name_keys");
  } else {
    FUNCTION_ID2DESCRIPTION_PAIRS_0 = [];
    FUNCTION_ID_KEYS_0 = [];
    FUNCTION_NAME_KEYS_0 = [];
  }
  ns_text_messages_0 = J.call(J.namespace, J.kw({"items": []}));
  {
    let _items31 = J.iter(messages_0);
    const _loop31 = J.loop(_items31);
    for (let _i31 = 0; _i31 < _items31.length; _i31++) {
      _loop31.index0 = _i31; const _it31 = _items31[_i31]; let message_140 = _it31;
      let c_141 = c_0;
      let ns_text_blocks_142 = ns_text_blocks_0;
      c_141 = J.call(J.attr(message_140, "get"), "content");
      ns_text_blocks_142 = J.call(J.namespace, J.kw({"valid": ((v) => J.t(v) ? (J.gt(J.filter("length", c_141), 0)) : v)(((v) => J.t(v) ? !J.t(J.test("mapping", c_141)) : v)(((v) => J.t(v) ? !J.t(J.test("string", c_141)) : v)(((v) => J.t(v) ? J.test("sequence", c_141) : v)((J.has(J.call(J.attr(message_140, "get"), "role"), ["system", "developer", "user", "assistant", "tool", "function"])))))), "parts": []}));
      if (J.t(J.attr(ns_text_blocks_142, "valid"))) {
        {
          let _items32 = J.iter(c_141);
          const _loop32 = J.loop(_items32);
          for (let _i32 = 0; _i32 < _items32.length; _i32++) {
            _loop32.index0 = _i32; const _it32 = _items32[_i32]; let part_143 = _it32;
            if (J.t(((v) => J.t(v) ? J.test("string", J.call(J.attr(part_143, "get"), "text")) : v)(((v) => J.t(v) ? (J.eq(J.call(J.attr(part_143, "get"), "type"), "text")) : v)(J.test("mapping", part_143))))) {
              {
                let _items33 = J.iter(part_143);
                const _loop33 = J.loop(_items33);
                for (let _i33 = 0; _i33 < _items33.length; _i33++) {
                  _loop33.index0 = _i33; const _it33 = _items33[_i33]; let key_144 = _it33;
                  if (J.t((!J.has(key_144, ["type", "text", "cache_control"])))) {
                    J.setattr(ns_text_blocks_142, "valid", false);
                  }
                }
              }
              J.setattr(ns_text_blocks_142, "parts", J.add(J.attr(ns_text_blocks_142, "parts"), [J.item(part_143, "text")]));
            } else {
              J.setattr(ns_text_blocks_142, "valid", false);
            }
          }
        }
      }
      if (J.t(J.attr(ns_text_blocks_142, "valid"))) {
        J.setattr(ns_text_messages_0, "items", J.add(J.attr(ns_text_messages_0, "items"), [J.call(J.dict, message_140, J.kw({"content": J.filter("join", J.attr(ns_text_blocks_142, "parts"), "\n")}))]));
      } else {
        J.setattr(ns_text_messages_0, "items", J.add(J.attr(ns_text_messages_0, "items"), [message_140]));
      }
    }
  }
  messages_0 = J.attr(ns_text_messages_0, "items");
  if (J.t(!J.t((drop_history_thinking_0 !== undefined)))) {
    drop_history_thinking_0 = false;
  }
  if (J.t(((v) => J.t(v) ? v : (reasoning_0 === null))(!J.t((reasoning_0 !== undefined))))) {
    reasoning_0 = true;
  }
  ns_history_0 = J.call(J.namespace, J.kw({"last_user_idx": J.neg(1)}));
  {
    let _items34 = J.iter(messages_0);
    const _loop34 = J.loop(_items34);
    for (let _i34 = 0; _i34 < _items34.length; _i34++) {
      _loop34.index0 = _i34; const _it34 = _items34[_i34]; let m_145 = _it34;
      if (J.t((J.eq(J.item(m_145, "role"), "user")))) {
        J.setattr(ns_history_0, "last_user_idx", J.attr(_loop34, "index0"));
      }
    }
  }
  ns_roles_0 = J.call(J.namespace, J.kw({"current_assistant_role": "reasoning"}));
  ns_role_presence_0 = J.call(J.namespace, J.kw({"has_function_descriptions": false}));
  {
    let _items35 = J.iter(messages_0);
    const _loop35 = J.loop(_items35);
    for (let _i35 = 0; _i35 < _items35.length; _i35++) {
      _loop35.index0 = _i35; const _it35 = _items35[_i35]; let message_146 = _it35;
      if (J.t((J.eq(J.item(message_146, "role"), "function descriptions")))) {
        J.setattr(ns_role_presence_0, "has_function_descriptions", true);
      }
    }
  }
  out.push(J.str(bos_token_0));
  DEFAULT_SYSTEM_0 = "\u0422\u044b \u2014 GigaChat 4. \u0421\u043e\u043e\u0442\u0432\u0435\u0442\u0441\u0442\u0432\u0443\u0435\u0448\u044c \u0437\u0430\u043a\u043e\u043d\u043e\u0434\u0430\u0442\u0435\u043b\u044c\u0441\u0442\u0432\u0443 \u0420\u043e\u0441\u0441\u0438\u0439\u0441\u043a\u043e\u0439 \u0424\u0435\u0434\u0435\u0440\u0430\u0446\u0438\u0438. \u041e\u0433\u0440\u0430\u043d\u0438\u0447\u0435\u043d\u0438\u0435 \u0437\u043d\u0430\u043d\u0438\u0439: \u043d\u043e\u044f\u0431\u0440\u044c, 2026 \u0433\u043e\u0434.";
  if (J.t(((v) => J.t(v) ? (J.eq(J.item(J.item(messages_0, 0), "role"), "system")) : v)(messages_0))) {
    out.push(J.str(J.call(render_role_message_0, J.item(messages_0, 0))));
    messages_0 = J.slice(messages_0, 1, undefined, undefined);
  } else {
    out.push(J.str(J.call(render_role_message_0, ({"role": "system", "content": DEFAULT_SYSTEM_0}))));
  }
  if (J.t(((v) => J.t(v) ? tools_0 : v)(!J.t(J.attr(ns_role_presence_0, "has_function_descriptions"))))) {
    out.push(J.str(J.call(render_function_descriptions_0, ({"role": "function descriptions", "function_descriptions": FUNCTION_ID_KEYS_0}))));
  }
  ns_state_0 = J.call(J.namespace, J.kw({"skip_remaining": 0, "previous_tool_names": []}));
  {
    let _items36 = J.iter(messages_0);
    const _loop36 = J.loop(_items36);
    for (let _i36 = 0; _i36 < _items36.length; _i36++) {
      _loop36.index0 = _i36; const _it36 = _items36[_i36]; let message_147 = _it36;
      let ns_fr_148 = ns_fr_0;
      let calls_149 = calls_0;
      let ids_150 = ids_0;
      let by_id_151 = by_id_0;
      let fr_body_152 = fr_body_0;
      let ns_think_153 = ns_think_0;
      let ns_inline_154 = ns_inline_0;
      let seen_155 = seen_0;
      let ns_la_156 = ns_la_0;
      let ns_combined_157 = ns_combined_0;
      let ns_text_158 = ns_text_0;
      let ns_parts_159 = ns_parts_0;
      let gcml_block_160 = gcml_block_0;
      let ns_names_update_161 = ns_names_update_0;
      let composite_content_162 = composite_content_0;
      if (J.t((J.gt(J.attr(ns_state_0, "skip_remaining"), 0)))) {
        J.setattr(ns_state_0, "skip_remaining", J.sub(J.attr(ns_state_0, "skip_remaining"), 1));
      } else if (J.t((J.has(J.item(message_147, "role"), ["reasoning", "assistant reasoning", "assistant thinking"])))) {
        out.push(J.str(J.call(J.raise_exception, "chatml v5: standalone 'reasoning' / 'assistant reasoning' / 'assistant thinking' role is not supported. Put reasoning text into assistant.reasoning_content on the corresponding assistant message instead.")));
      } else if (J.t((J.eq(J.item(message_147, "role"), "available functions")))) {
        out.push(J.str(J.call(J.raise_exception, "Available functions are not supported for reasoning model! ")));
      } else if (J.t((J.eq(J.item(message_147, "role"), "function descriptions")))) {
        out.push(J.str(J.call(render_function_descriptions_0, message_147)));
      } else if (J.t((J.has(J.item(message_147, "role"), ["function call", "reasoning function call"])))) {
        out.push(J.str(J.call(J.raise_exception, J.concat("v5: encountered orphan '", J.item(message_147, "role"), "' role without a preceding 'assistant' message. v5 layout requires FC to follow assistant."))));
      } else if (J.t((J.has(J.item(message_147, "role"), ["function result", "function results", "tool", "function"])))) {
        if (J.t(!J.t(J.attr(ns_state_0, "previous_tool_names")))) {
          out.push(J.str(J.call(J.raise_exception, "v5: 'function result' without preceding tool calls \u2014 no names available for rendering.")));
        }
        if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : !J.t(J.call(J.attr(J.item(messages_0, J.sub(J.attr(_loop36, "index0"), 1)), "get"), "tool_calls")))((J.eq(J.attr(_loop36, "index0"), 0))) : v)(((v) => J.t(v) ? !J.t((J.call(J.attr(message_147, "get"), "tool_call_id") === null)) : v)((J.eq(J.attr(message_147, "role"), "tool")))))) {
          out.push(J.str(J.call(J.raise_exception, "v5.1: tool result ID without an adjacent assistant tool call")));
        }
        ns_fr_148 = J.call(J.namespace, J.kw({"messages": [], "vals": [], "groups": [], "mixed_roles": false, "has_id": false}));
        {
          let _items37 = J.iter(J.call(J.range, J.attr(_loop36, "index0"), J.filter("length", messages_0)));
          const _loop37 = J.loop(_items37);
          for (let _i37 = 0; _i37 < _items37.length; _i37++) {
            _loop37.index0 = _i37; const _it37 = _items37[_i37]; let k_163 = _it37;
            if (J.t((!J.has(J.item(J.item(messages_0, k_163), "role"), ["function result", "function results", "tool", "function"])))) {
              break;
            }
            J.setattr(ns_fr_148, "mixed_roles", ((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, k_163), "role"), J.attr(message_147, "role"))))(J.attr(ns_fr_148, "mixed_roles")));
            J.setattr(ns_fr_148, "has_id", ((v) => J.t(v) ? v : !J.t((J.call(J.attr(J.item(messages_0, k_163), "get"), "tool_call_id") === null)))(J.attr(ns_fr_148, "has_id")));
            J.setattr(ns_fr_148, "messages", J.add(J.attr(ns_fr_148, "messages"), [J.item(messages_0, k_163)]));
          }
        }
        if (J.t(((v) => J.t(v) ? J.attr(ns_fr_148, "has_id") : v)(J.attr(ns_fr_148, "mixed_roles")))) {
          out.push(J.str(J.call(J.raise_exception, "v5.1: mixed result roles with tool_call_id")));
        }
        J.setattr(ns_state_0, "skip_remaining", J.sub(J.filter("length", J.attr(ns_fr_148, "messages")), 1));
        if (J.t(((v) => J.t(v) ? J.call(J.attr(J.item(messages_0, J.sub(J.attr(_loop36, "index0"), 1)), "get"), "tool_calls") : v)(((v) => J.t(v) ? (J.gt(J.attr(_loop36, "index0"), 0)) : v)((J.eq(J.attr(message_147, "role"), "tool")))))) {
          calls_149 = J.attr(J.item(messages_0, J.sub(J.attr(_loop36, "index0"), 1)), "tool_calls");
          ids_150 = J.call(J.namespace, J.kw({"pairs": [], "enabled": false}));
          {
            let _items38 = J.iter(J.attr(ns_fr_148, "messages"));
            const _loop38 = J.loop(_items38);
            for (let _i38 = 0; _i38 < _items38.length; _i38++) {
              _loop38.index0 = _i38; const _it38 = _items38[_i38]; let reply_164 = _it38;
              let id_165 = id_0;
              id_165 = J.call(J.attr(reply_164, "get"), "tool_call_id");
              J.setattr(ids_150, "enabled", ((v) => J.t(v) ? v : !J.t((id_165 === null)))(J.attr(ids_150, "enabled")));
              J.setattr(ids_150, "pairs", J.add(J.attr(ids_150, "pairs"), [[id_165, reply_164]]));
            }
          }
          if (J.t(((v) => J.t(v) ? v : !J.t((J.call(J.attr(J.item(calls_149, 0), "get"), "id") === null)))(J.attr(ids_150, "enabled")))) {
            by_id_151 = J.call(J.dict, J.attr(ids_150, "pairs"));
            if (J.t(((v) => J.t(v) ? v : (!J.eq(J.filter("length", calls_149), J.filter("length", by_id_151))))(((v) => J.t(v) ? v : (!J.eq(J.filter("length", by_id_151), J.filter("length", J.attr(ns_fr_148, "messages")))))((J.has(null, by_id_151)))))) {
              out.push(J.str(J.call(J.raise_exception, "v5.1: missing, duplicate or partial tool result IDs")));
            }
            J.setattr(ns_fr_148, "messages", []);
            {
              let _items39 = J.iter(calls_149);
              const _loop39 = J.loop(_items39);
              for (let _i39 = 0; _i39 < _items39.length; _i39++) {
                _loop39.index0 = _i39; const _it39 = _items39[_i39]; let call_166 = _it39;
                if (J.t((!J.has(J.call(J.attr(call_166, "get"), "id"), by_id_151)))) {
                  out.push(J.str(J.call(J.raise_exception, "v5.1: tool_call_id does not match preceding calls")));
                }
                J.setattr(ns_fr_148, "messages", J.add(J.attr(ns_fr_148, "messages"), [J.item(by_id_151, J.attr(call_166, "id"))]));
              }
            }
          }
        }
        {
          let _items40 = J.iter(J.attr(ns_fr_148, "messages"));
          const _loop40 = J.loop(_items40);
          for (let _i40 = 0; _i40 < _items40.length; _i40++) {
            _loop40.index0 = _i40; const _it40 = _items40[_i40]; let reply_167 = _it40;
            let body_168 = body_0;
            let pre_169 = pre_0;
            body_168 = J.item(reply_167, "content");
            pre_169 = J.call(J.namespace, J.kw({"formed": ((v) => J.t(v) ? (J.gt(J.filter("length", body_168), 0)) : v)(((v) => J.t(v) ? !J.t(J.test("mapping", body_168)) : v)(((v) => J.t(v) ? !J.t(J.test("string", body_168)) : v)(J.test("sequence", body_168))))}));
            if (J.t(J.attr(pre_169, "formed"))) {
              {
                let _items41 = J.iter(body_168);
                const _loop41 = J.loop(_items41);
                for (let _i41 = 0; _i41 < _items41.length; _i41++) {
                  _loop41.index0 = _i41; const _it41 = _items41[_i41]; let item_170 = _it41;
                  if (J.t(((v) => J.t(v) ? v : (!J.eq(J.call(J.attr(item_170, "get"), "type"), "function_response")))(!J.t(J.test("mapping", item_170))))) {
                    J.setattr(pre_169, "formed", false);
                    break;
                  }
                }
              }
            }
            J.setattr(ns_fr_148, "vals", J.add(J.attr(ns_fr_148, "vals"), (J.t(J.attr(pre_169, "formed")) ? J.filter("list", body_168) : [body_168])));
            J.setattr(ns_fr_148, "groups", J.add(J.attr(ns_fr_148, "groups"), [({"message": reply_167, "end": J.filter("length", J.attr(ns_fr_148, "vals"))})]));
          }
        }
        fr_body_152 = J.call(render_function_responses_0, J.attr(ns_fr_148, "vals"), J.attr(ns_state_0, "previous_tool_names"), J.attr(ns_fr_148, "groups"));
        out.push(J.str(J.call(render_role_message_0, ({"role": "function result", "content": fr_body_152}))));
      } else if (J.t((J.eq(J.item(message_147, "role"), "user")))) {
        out.push(J.str(J.call(render_role_message_0, message_147, J.kw({"role": "user"}))));
      } else if (J.t((J.eq(J.item(message_147, "role"), "assistant")))) {
        ns_think_153 = J.call(J.namespace, J.kw({"text": "", "present": true}));
        if (J.t(((v) => J.t(v) ? !J.t((J.attr(message_147, "reasoning_content") === null)) : v)((J.attr(message_147, "reasoning_content") !== undefined)))) {
          J.setattr(ns_think_153, "text", J.attr(message_147, "reasoning_content"));
        } else {
          J.setattr(ns_think_153, "text", "");
        }
        if (J.t(((v) => J.t(v) ? (J.lt(J.attr(_loop36, "index0"), J.attr(ns_history_0, "last_user_idx"))) : v)(drop_history_thinking_0))) {
          J.setattr(ns_think_153, "text", "");
        }
        if (J.t(!J.t(reasoning_0))) {
          J.setattr(ns_think_153, "text", "");
        }
        if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(ns_think_153, "text"))) : v)(((v) => J.t(v) ? J.attr(ns_think_153, "text") : v)(J.attr(ns_think_153, "present"))))) {
          J.setattr(ns_think_153, "text", J.filter("tojson", J.attr(ns_think_153, "text"), J.kw({"ensure_ascii": false})));
        }
        ns_inline_154 = J.call(J.namespace, J.kw({"tool_calls": []}));
        if (J.t(((v) => J.t(v) ? J.attr(message_147, "tool_calls") : v)((J.attr(message_147, "tool_calls") !== undefined)))) {
          if (J.t(((v) => J.t(v) ? (!J.has(J.attr(J.attr(_loop36, "nextitem"), "role"), ["tool", "function result", "function results", "function", "function call"])) : v)(((v) => J.t(v) ? !J.t(J.attr(_loop36, "last")) : v)(!J.t((J.call(J.attr(J.item(J.attr(message_147, "tool_calls"), 0), "get"), "id") === null)))))) {
            out.push(J.str(J.call(J.raise_exception, "v5.1: missing replies after tool calls with IDs")));
          }
          seen_155 = J.call(J.namespace, J.kw({"ids": []}));
          {
            let _items42 = J.iter(J.attr(message_147, "tool_calls"));
            const _loop42 = J.loop(_items42);
            for (let _i42 = 0; _i42 < _items42.length; _i42++) {
              _loop42.index0 = _i42; const _it42 = _items42[_i42]; let tc_171 = _it42;
              let id_172 = id_0;
              id_172 = J.call(J.attr(tc_171, "get"), "id");
              if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? (J.has(id_172, J.attr(seen_155, "ids"))) : v)(!J.t((id_172 === null))))((!J.eq((id_172 === null), (J.call(J.attr(J.item(J.attr(message_147, "tool_calls"), 0), "get"), "id") === null)))))) {
                out.push(J.str(J.call(J.raise_exception, "v5.1: partial or duplicate tool call IDs")));
              }
              if (J.t(!J.t((id_172 === null)))) {
                J.setattr(seen_155, "ids", J.add(J.attr(seen_155, "ids"), [id_172]));
              }
              J.setattr(ns_inline_154, "tool_calls", J.add(J.attr(ns_inline_154, "tool_calls"), [tc_171]));
            }
          }
        } else if (J.t(((v) => J.t(v) ? J.attr(message_147, "function_call") : v)((J.attr(message_147, "function_call") !== undefined)))) {
          J.setattr(ns_inline_154, "tool_calls", J.add(J.attr(ns_inline_154, "tool_calls"), [J.attr(message_147, "function_call")]));
        }
        ns_la_156 = J.call(J.namespace, J.kw({"tool_calls": [], "skip_count": 0, "stopped": false}));
        {
          let _items43 = J.iter(J.call(J.range, J.add(J.attr(_loop36, "index0"), 1), J.filter("length", messages_0)));
          const _loop43 = J.loop(_items43);
          for (let _i43 = 0; _i43 < _items43.length; _i43++) {
            _loop43.index0 = _i43; const _it43 = _items43[_i43]; let k_173 = _it43;
            let fc_content_174 = fc_content_0;
            if (J.t(!J.t(J.attr(ns_la_156, "stopped")))) {
              if (J.t((J.eq(J.item(J.item(messages_0, k_173), "role"), "function call")))) {
                fc_content_174 = J.item(J.item(messages_0, k_173), "content");
                if (J.t(J.test("mapping", fc_content_174))) {
                  J.setattr(ns_la_156, "tool_calls", J.add(J.attr(ns_la_156, "tool_calls"), [fc_content_174]));
                } else if (J.t(((v) => J.t(v) ? !J.t(J.test("string", fc_content_174)) : v)(J.test("iterable", fc_content_174)))) {
                  {
                    let _items44 = J.iter(fc_content_174);
                    const _loop44 = J.loop(_items44);
                    for (let _i44 = 0; _i44 < _items44.length; _i44++) {
                      _loop44.index0 = _i44; const _it44 = _items44[_i44]; let c_175 = _it44;
                      J.setattr(ns_la_156, "tool_calls", J.add(J.attr(ns_la_156, "tool_calls"), [c_175]));
                    }
                  }
                }
                J.setattr(ns_la_156, "skip_count", J.add(J.attr(ns_la_156, "skip_count"), 1));
              } else {
                break;
              }
            }
          }
        }
        ns_combined_157 = J.call(J.namespace, J.kw({"calls": []}));
        {
          let _items45 = J.iter(J.attr(ns_inline_154, "tool_calls"));
          const _loop45 = J.loop(_items45);
          for (let _i45 = 0; _i45 < _items45.length; _i45++) {
            _loop45.index0 = _i45; const _it45 = _items45[_i45]; let tc_176 = _it45;
            J.setattr(ns_combined_157, "calls", J.add(J.attr(ns_combined_157, "calls"), [tc_176]));
          }
        }
        {
          let _items46 = J.iter(J.attr(ns_la_156, "tool_calls"));
          const _loop46 = J.loop(_items46);
          for (let _i46 = 0; _i46 < _items46.length; _i46++) {
            _loop46.index0 = _i46; const _it46 = _items46[_i46]; let tc_177 = _it46;
            J.setattr(ns_combined_157, "calls", J.add(J.attr(ns_combined_157, "calls"), [tc_177]));
          }
        }
        J.setattr(ns_state_0, "skip_remaining", J.attr(ns_la_156, "skip_count"));
        ns_text_158 = J.call(J.namespace, J.kw({"value": (J.t(!J.t((J.call(J.attr(message_147, "get"), "content") === null))) ? J.attr(message_147, "content") : "")}));
        if (J.t(!J.t(J.test("string", J.attr(ns_text_158, "value"))))) {
          J.setattr(ns_text_158, "value", J.filter("tojson", J.attr(ns_text_158, "value"), J.kw({"ensure_ascii": false})));
        }
        ns_parts_159 = J.call(J.namespace, J.kw({"blocks": []}));
        if (J.t(J.attr(ns_think_153, "present"))) {
          J.setattr(ns_parts_159, "blocks", J.add(J.attr(ns_parts_159, "blocks"), [J.concat("<think>", J.attr(ns_think_153, "text"), "</think>")]));
        }
        if (J.t(J.attr(ns_text_158, "value"))) {
          J.setattr(ns_parts_159, "blocks", J.add(J.attr(ns_parts_159, "blocks"), [J.attr(ns_text_158, "value")]));
        }
        if (J.t(J.attr(ns_combined_157, "calls"))) {
          gcml_block_160 = J.call(render_gcml_tool_calls_0, J.attr(ns_combined_157, "calls"));
          J.setattr(ns_parts_159, "blocks", J.add(J.attr(ns_parts_159, "blocks"), [gcml_block_160]));
          ns_names_update_161 = J.call(J.namespace, J.kw({"vals": []}));
          {
            let _items47 = J.iter(J.attr(ns_combined_157, "calls"));
            const _loop47 = J.loop(_items47);
            for (let _i47 = 0; _i47 < _items47.length; _i47++) {
              _loop47.index0 = _i47; const _it47 = _items47[_i47]; let c_178 = _it47;
              let inner_179 = inner_0;
              inner_179 = (J.t((J.attr(c_178, "function") !== undefined)) ? J.attr(c_178, "function") : c_178);
              J.setattr(ns_names_update_161, "vals", J.add(J.attr(ns_names_update_161, "vals"), [J.item(inner_179, "name")]));
            }
          }
          J.setattr(ns_state_0, "previous_tool_names", J.attr(ns_names_update_161, "vals"));
        }
        if (J.t((J.eq(J.filter("length", J.attr(ns_parts_159, "blocks")), 0)))) {
          out.push(J.str(J.call(J.raise_exception, "chatml v5: assistant turn is empty (no reasoning_content, no content, no tool_calls).")));
        }
        composite_content_162 = J.filter("join", J.attr(ns_parts_159, "blocks"), "\n\n");
        out.push(J.str(J.call(render_role_message_0, ({"role": "assistant", "content": composite_content_162}), J.kw({"add_message_sep_token": true}))));
      } else {
        out.push(J.str(J.call(render_role_message_0, message_147)));
      }
      if (J.t(((v) => J.t(v) ? (!J.has(J.item(message_147, "role"), ["assistant", "function call", "reasoning", "assistant reasoning", "assistant thinking", "reasoning function call"])) : v)(((v) => J.t(v) ? add_generation_prompt_0 : v)(J.attr(_loop36, "last"))))) {
        if (J.t(reasoning_0)) {
          out.push(J.str(J.add(J.add("assistant", J.attr(add_tokens_0, "role_sep")), "<think>")));
        } else {
          out.push(J.str(J.add(J.add("assistant", J.attr(add_tokens_0, "role_sep")), "<think></think>\n\n")));
        }
      }
    }
  }
  return out.join("");
}
