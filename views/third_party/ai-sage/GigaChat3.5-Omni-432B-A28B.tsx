// Converted from the chat template of ai-sage/GigaChat3.5-Omni-432B-A28B by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let json_schema_to_typescript_0 = ctx["json_schema_to_typescript"];
  let render_tool_namespace_0 = ctx["render_tool_namespace"];
  let align_json_order_to_schema_0 = ctx["align_json_order_to_schema"];
  let render_examples_0 = ctx["render_examples"];
  let prepare_devsystem_0 = ctx["prepare_devsystem"];
  let is_content_parts_0 = ctx["is_content_parts"];
  let render_content_parts_0 = ctx["render_content_parts"];
  let render_role_message_0 = ctx["render_role_message"];
  let render_function_descriptions_0 = ctx["render_function_descriptions"];
  let render_gcml_parameter_0 = ctx["render_gcml_parameter"];
  let render_gcml_invoke_0 = ctx["render_gcml_invoke"];
  let render_gcml_tool_calls_0 = ctx["render_gcml_tool_calls"];
  let render_function_response_0 = ctx["render_function_response"];
  let render_function_responses_0 = ctx["render_function_responses"];
  let devsystem_date_0 = ctx["devsystem_date"];
  let now_0 = ctx["now"];
  let weekdays_0 = ctx["weekdays"];
  let DEVSYSTEM_0 = ctx["DEVSYSTEM"];
  let add_tokens_0 = ctx["add_tokens"];
  let ns_0 = ctx["ns"];
  let FUNCTION_ID2DESCRIPTION_0 = ctx["FUNCTION_ID2DESCRIPTION"];
  let FUNCTION_NAME2DESCRIPTION_0 = ctx["FUNCTION_NAME2DESCRIPTION"];
  let reasoning_0 = ctx["reasoning"];
  let use_devsystem_0 = ctx["use_devsystem"];
  let use_suggester_0 = ctx["use_suggester"];
  let use_system_0 = ctx["use_system"];
  let drop_history_thinking_0 = ctx["drop_history_thinking"];
  let ns_history_0 = ctx["ns_history"];
  let ns_roles_0 = ctx["ns_roles"];
  let ns_role_presence_0 = ctx["ns_role_presence"];
  let devsystem_content_0 = ctx["devsystem_content"];
  let messages_0 = ctx["messages"];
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
  let ns_mm_0 = ctx["ns_mm"];
  let file_0 = ctx["file"];
  let message_content_0 = ctx["message_content"];
  let ns_embed_result_0 = ctx["ns_embed_result"];
  let message_final_content_0 = ctx["message_final_content"];
  let tokenized_0 = ctx["tokenized"];
  let placeholder_0 = ctx["placeholder"];
  let function_ids_0 = ctx["function_ids"];
  let ns_current_tools_0 = ctx["ns_current_tools"];
  let content_0 = ctx["content"];
  let inner_0 = ctx["inner"];
  let args_0 = ctx["args"];
  let ns_params_0 = ctx["ns_params"];
  let ns_inv_0 = ctx["ns_inv"];
  let ns_strip_0 = ctx["ns_strip"];
  let body_0 = ctx["body"];
  let items_0 = ctx["items"];
  let ns_resp_0 = ctx["ns_resp"];
  let current_date_0 = ctx["current_date"];
  let tools_0 = ctx["tools"] ?? null;
  let id_key_0 = ctx["id_key"];
  let name_key_0 = ctx["name_key"];
  let bos_token_0 = ctx["bos_token"];
  let default_devsystem_0 = ctx["default_devsystem"];
  let ns_fr_0 = ctx["ns_fr"];
  let _c0_0 = ctx["_c0"];
  let fr_body_0 = ctx["fr_body"];
  let added_files_0 = ctx["added_files"];
  let ns_think_0 = ctx["ns_think"];
  let ns_inline_0 = ctx["ns_inline"];
  let ns_la_0 = ctx["ns_la"];
  let ns_combined_0 = ctx["ns_combined"];
  let ns_text_0 = ctx["ns_text"];
  let ns_parts_0 = ctx["ns_parts"];
  let gcml_block_0 = ctx["gcml_block"];
  let ns_names_update_0 = ctx["ns_names_update"];
  let composite_content_0 = ctx["composite_content"];
  let last_effective_idx_0 = ctx["last_effective_idx"];
  let is_final_assistant_0 = ctx["is_final_assistant"];
  let _ck_0 = ctx["_ck"];
  let fc_content_0 = ctx["fc_content"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  let eos_token_0 = ctx["eos_token"];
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
            } else if (J.t((J.has(J.call(J.attr(schema_1, "get"), "format"), ["date-time", "date"])))) {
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
        props_20 = J.call(J.attr(J.dict, "from_keys"), J.attr(ns_19, "pairs"));
        required_21 = J.add(J.call(J.attr(schema_1, "get"), "required", []), ["[key: string]"]);
        {
          let _items8 = J.iter(J.call(J.attr(props_20, "items")));
          const _loop8 = J.loop(_items8);
          for (let _i8 = 0; _i8 < _items8.length; _i8++) {
            _loop8.index0 = _i8; const _it8 = _items8[_i8]; let [key_39, val_40] = J.unpack(_it8, 2);
            let type_str_41 = type_str_0;
            let default_42 = default_0;
            if (J.t(J.test("string", J.call(J.attr(val_40, "get"), "description")))) {
              {
                let _items9 = J.iter(J.call(J.attr(J.item(val_40, "description"), "splitlines")));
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
        out.push(J.str(J.add(J.slice(indent_2, undefined, J.neg(indent_factor_3), undefined), "}")));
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
        } else if (J.t((J.has(J.call(J.attr(schema_1, "get"), "format"), ["date-time", "date"])))) {
          out.push(J.str("Date"));
        } else {
          out.push(J.str("string"));
        }
      } else if (J.t((J.has(ty_17, ["number", "integer", "int", "float"])))) {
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
            let _items15 = J.iter(J.call(J.attr(J.item(tool_53, "description"), "splitlines")));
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
      new_obj_67 = J.call(J.attr(J.dict, "from_keys"), J.attr(ns_64, "kv_list"));
      out.push(J.str("{"));
      ns_new_obj_68 = J.call(J.namespace, J.kw({"result": []}));
      {
        let _items17 = J.iter(J.call(J.attr(new_obj_67, "items")));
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
  prepare_devsystem_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_87 = k.caller;
    let devsystem_85 = p.length > 0 ? p[0] : "devsystem" in k ? k["devsystem"] : undefined;
    let add_tokens_86 = p.length > 1 ? p[1] : "add_tokens" in k ? k["add_tokens"] : undefined;
    if (J.t(((v) => J.t(v) ? v : (!J.has(J.attr(add_tokens_86, "message_sep"), devsystem_85)))((!J.has(J.attr(add_tokens_86, "role_sep"), devsystem_85))))) {
      devsystem_85 = J.filter("replace", J.filter("replace", devsystem_85, "<|role_sep|>", "<|role_sep|>\n"), "<|message_sep|>", "<|message_sep|>\n\n");
    }
    out.push(J.str(devsystem_85));
    return out.join("");
  };
  is_content_parts_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_89 = k.caller;
    let content_88 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    if (J.t(((v) => J.t(v) ? (J.has("type", J.item(content_88, 0))) : v)(((v) => J.t(v) ? J.test("mapping", J.item(content_88, 0)) : v)(((v) => J.t(v) ? (J.gt(J.filter("length", content_88), 0)) : v)(((v) => J.t(v) ? !J.t(J.test("mapping", content_88)) : v)(((v) => J.t(v) ? !J.t(J.test("string", content_88)) : v)(J.test("sequence", content_88)))))))) {
      out.push(J.str("true"));
    }
    return out.join("");
  };
  render_content_parts_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_93 = k.caller;
    let parts_90 = p.length > 0 ? p[0] : "parts" in k ? k["parts"] : undefined;
    let add_tokens_91 = p.length > 1 ? p[1] : "add_tokens" in k ? k["add_tokens"] : undefined;
    let files_only_92 = p.length > 2 ? p[2] : "files_only" in k ? k["files_only"] : false;
    let ns_mm_94 = ns_mm_0;
    ns_mm_94 = J.call(J.namespace, J.kw({"text": "", "files": [], "image": 0, "video": 0, "audio": 0}));
    {
      let _items21 = J.iter(parts_90);
      const _loop21 = J.loop(_items21);
      for (let _i21 = 0; _i21 < _items21.length; _i21++) {
        _loop21.index0 = _i21; const _it21 = _items21[_i21]; let item_95 = _it21;
        let file_96 = file_0;
        if (J.t((J.has(J.item(item_95, "type"), ["image", "image_url"])))) {
          J.setattr(ns_mm_94, "image", J.add(J.attr(ns_mm_94, "image"), 1));
          file_96 = J.call(J.dict, J.kw({"id": J.concat("img_", J.attr(ns_mm_94, "image")), "name": "image", "type": "image"}));
        } else if (J.t((J.has(J.item(item_95, "type"), ["video", "video_url"])))) {
          J.setattr(ns_mm_94, "video", J.add(J.attr(ns_mm_94, "video"), 1));
          file_96 = J.call(J.dict, J.kw({"id": J.concat("vid_", J.attr(ns_mm_94, "video")), "name": "video", "type": "video"}));
        } else if (J.t((J.has(J.item(item_95, "type"), ["audio", "audio_url", "input_audio"])))) {
          J.setattr(ns_mm_94, "audio", J.add(J.attr(ns_mm_94, "audio"), 1));
          file_96 = J.call(J.dict, J.kw({"id": J.concat("aud_", J.attr(ns_mm_94, "audio")), "name": "audio", "type": "audio"}));
        } else {
          file_96 = null;
        }
        if (J.t(file_96)) {
          J.setattr(ns_mm_94, "files", J.add(J.attr(ns_mm_94, "files"), [file_96]));
          J.setattr(ns_mm_94, "text", J.concat(J.attr(ns_mm_94, "text"), J.attr(add_tokens_91, "file_start"), J.filter("tojson", file_96), J.item(add_tokens_91, J.item(file_96, "type")), J.attr(add_tokens_91, "file_end")));
        } else if (J.t((J.eq(J.item(item_95, "type"), "text")))) {
          J.setattr(ns_mm_94, "text", J.concat(J.attr(ns_mm_94, "text"), J.call(J.attr(item_95, "get"), "text", "")));
        } else {
          J.setattr(ns_mm_94, "text", J.concat(J.attr(ns_mm_94, "text"), J.filter("tojson", item_95, J.kw({"ensure_ascii": false}))));
        }
      }
    }
    out.push(J.str((J.t(files_only_92) ? J.filter("tojson", J.attr(ns_mm_94, "files")) : J.attr(ns_mm_94, "text"))));
    return out.join("");
  };
  render_role_message_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_100 = k.caller;
    let message_97 = p.length > 0 ? p[0] : "message" in k ? k["message"] : undefined;
    let role_98 = p.length > 1 ? p[1] : "role" in k ? k["role"] : null;
    let add_message_sep_token_99 = p.length > 2 ? p[2] : "add_message_sep_token" in k ? k["add_message_sep_token"] : true;
    let message_content_101 = message_content_0;
    let ns_embed_result_102 = ns_embed_result_0;
    let message_final_content_103 = message_final_content_0;
    if (J.t(!J.t(role_98))) {
      role_98 = J.item(message_97, "role");
    }
    message_content_101 = (J.t(!J.t((J.item(message_97, "content") === null))) ? J.item(message_97, "content") : "");
    if (J.t(J.call(is_content_parts_0, message_content_101))) {
      message_content_101 = J.call(render_content_parts_0, message_content_101, add_tokens_0);
    } else if (J.t(!J.t(J.test("string", message_content_101)))) {
      message_content_101 = J.filter("tojson", message_content_101, J.kw({"ensure_ascii": false}));
    }
    if (J.t(J.call(J.attr(message_97, "get"), "embed_files", []))) {
      ns_embed_result_102 = J.call(J.namespace, J.kw({"result_text": message_content_101}));
      {
        let _items22 = J.iter(J.slice(J.attr(message_97, "embed_files"), undefined, undefined, J.neg(1)));
        const _loop22 = J.loop(_items22);
        for (let _i22 = 0; _i22 < _items22.length; _i22++) {
          _loop22.index0 = _i22; const _it22 = _items22[_i22]; let f_104 = _it22;
          let tokenized_105 = tokenized_0;
          let placeholder_106 = placeholder_0;
          tokenized_105 = J.concat(J.attr(add_tokens_0, "file_start"), J.filter("tojson", J.call(J.dict, J.kw({"id": J.filter("string", J.attr(f_104, "id")), "name": J.filter("string", J.attr(f_104, "name")), "type": J.filter("string", J.attr(f_104, "type"))}))), (J.t((!J.eq(J.attr(f_104, "type"), "doc"))) ? J.item(add_tokens_0, J.attr(f_104, "type")) : J.filter("default", J.attr(f_104, "content"), "")), J.attr(add_tokens_0, "file_end"));
          if (J.t(J.call(J.attr(message_97, "get"), "file_placeholders", false))) {
            placeholder_106 = J.concat("<file_placeholder_", J.attr(f_104, "id"), ">");
            J.setattr(ns_embed_result_102, "result_text", J.filter("replace", J.attr(ns_embed_result_102, "result_text"), placeholder_106, tokenized_105));
          } else {
            J.setattr(ns_embed_result_102, "result_text", J.add(tokenized_105, J.attr(ns_embed_result_102, "result_text")));
          }
        }
      }
      message_final_content_103 = J.attr(ns_embed_result_102, "result_text");
    } else {
      message_final_content_103 = message_content_101;
    }
    out.push(J.str(J.add(J.add(J.add(role_98, (J.t(role_98) ? J.attr(add_tokens_0, "role_sep") : "")), message_final_content_103), (J.t(add_message_sep_token_99) ? J.attr(add_tokens_0, "message_sep") : ""))));
    return out.join("");
  };
  render_function_descriptions_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_108 = k.caller;
    let message_107 = p.length > 0 ? p[0] : "message" in k ? k["message"] : undefined;
    let function_ids_109 = function_ids_0;
    let ns_current_tools_110 = ns_current_tools_0;
    let content_111 = content_0;
    if (J.t((!J.has("function_descriptions", message_107)))) {
      out.push(J.str(J.call(J.raise_exception, "no 'function_descriptions' field provided for function description role!!!")));
    }
    function_ids_109 = J.item(message_107, "function_descriptions");
    ns_current_tools_110 = J.call(J.namespace, J.kw({"tools": []}));
    {
      let _items23 = J.iter(function_ids_109);
      const _loop23 = J.loop(_items23);
      for (let _i23 = 0; _i23 < _items23.length; _i23++) {
        _loop23.index0 = _i23; const _it23 = _items23[_i23]; let idx_112 = _it23;
        J.setattr(ns_current_tools_110, "tools", J.add(J.attr(ns_current_tools_110, "tools"), [J.item(FUNCTION_ID2DESCRIPTION_0, idx_112)]));
      }
    }
    content_111 = J.add(J.call(render_tool_namespace_0, "functions", J.attr(ns_current_tools_110, "tools")), J.call(render_examples_0, J.attr(ns_current_tools_110, "tools")));
    out.push(J.str(J.call(render_role_message_0, ({"role": "function descriptions", "content": content_111}))));
    return out.join("");
  };
  render_gcml_parameter_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_115 = k.caller;
    let name_113 = p.length > 0 ? p[0] : "name" in k ? k["name"] : undefined;
    let value_114 = p.length > 1 ? p[1] : "value" in k ? k["value"] : undefined;
    if (J.t(J.test("string", value_114))) {
      out.push(J.str(J.concat("<\uff5cGCML\uff5cparameter name=\"", name_113, "\" string=\"true\">", value_114, "</\uff5cGCML\uff5cparameter>")));
    } else {
      out.push(J.str(J.concat("<\uff5cGCML\uff5cparameter name=\"", name_113, "\" string=\"false\">", J.filter("tojson", value_114, J.kw({"ensure_ascii": false})), "</\uff5cGCML\uff5cparameter>")));
    }
    return out.join("");
  };
  render_gcml_invoke_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_117 = k.caller;
    let call_116 = p.length > 0 ? p[0] : "call" in k ? k["call"] : undefined;
    let inner_118 = inner_0;
    let args_119 = args_0;
    let ns_params_120 = ns_params_0;
    inner_118 = call_116;
    if (J.t(J.attr(inner_118, "function"))) {
      inner_118 = J.attr(inner_118, "function");
    }
    args_119 = J.call(J.attr(inner_118, "get"), "arguments", ({}));
    if (J.t(J.test("string", args_119))) {
      out.push(J.str(J.call(J.raise_exception, "v5: function call arguments must be a dict (got string). Parse JSON before passing to chat_template.")));
    }
    out.push(J.str(J.concat("<\uff5cGCML\uff5cinvoke name=\"", J.item(inner_118, "name"), "\">\n")));
    if (J.t(args_119)) {
      ns_params_120 = J.call(J.namespace, J.kw({"lines": []}));
      {
        let _items24 = J.iter(J.call(J.attr(args_119, "items")));
        const _loop24 = J.loop(_items24);
        for (let _i24 = 0; _i24 < _items24.length; _i24++) {
          _loop24.index0 = _i24; const _it24 = _items24[_i24]; let [k_121, v_122] = J.unpack(_it24, 2);
          J.setattr(ns_params_120, "lines", J.add(J.attr(ns_params_120, "lines"), [J.call(render_gcml_parameter_0, k_121, v_122)]));
        }
      }
      out.push(J.str(J.filter("join", J.attr(ns_params_120, "lines"), "\n")), J.str("\n"));
    }
    out.push(J.str("</\uff5cGCML\uff5cinvoke>"));
    return out.join("");
  };
  render_gcml_tool_calls_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_124 = k.caller;
    let calls_123 = p.length > 0 ? p[0] : "calls" in k ? k["calls"] : undefined;
    let ns_inv_125 = ns_inv_0;
    ns_inv_125 = J.call(J.namespace, J.kw({"blocks": []}));
    {
      let _items25 = J.iter(calls_123);
      const _loop25 = J.loop(_items25);
      for (let _i25 = 0; _i25 < _items25.length; _i25++) {
        _loop25.index0 = _i25; const _it25 = _items25[_i25]; let call_126 = _it25;
        J.setattr(ns_inv_125, "blocks", J.add(J.attr(ns_inv_125, "blocks"), [J.call(render_gcml_invoke_0, call_126)]));
      }
    }
    out.push(J.str("<\uff5cGCML\uff5ctool_calls>\n"), J.str(J.filter("join", J.attr(ns_inv_125, "blocks"), "\n")), J.str("\n</\uff5cGCML\uff5ctool_calls>"));
    return out.join("");
  };
  render_function_response_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_129 = k.caller;
    let name_127 = p.length > 0 ? p[0] : "name" in k ? k["name"] : undefined;
    let item_128 = p.length > 1 ? p[1] : "item" in k ? k["item"] : undefined;
    let ns_strip_130 = ns_strip_0;
    let body_131 = body_0;
    if (J.t(J.test("mapping", item_128))) {
      ns_strip_130 = J.call(J.namespace, J.kw({"pairs": []}));
      {
        let _items26 = J.iter(J.call(J.attr(item_128, "items")));
        const _loop26 = J.loop(_items26);
        for (let _i26 = 0; _i26 < _items26.length; _i26++) {
          _loop26.index0 = _i26; const _it26 = _items26[_i26]; let [k_132, v_133] = J.unpack(_it26, 2);
          if (J.t((!J.eq(k_132, "id")))) {
            J.setattr(ns_strip_130, "pairs", J.add(J.attr(ns_strip_130, "pairs"), [[k_132, v_133]]));
          }
        }
      }
      body_131 = J.filter("tojson", J.call(J.attr(J.dict, "from_keys"), J.attr(ns_strip_130, "pairs")), J.kw({"ensure_ascii": false}));
    } else if (J.t(J.test("string", item_128))) {
      body_131 = item_128;
    } else {
      body_131 = J.filter("tojson", item_128, J.kw({"ensure_ascii": false}));
    }
    out.push(J.str(J.concat("<function_response name=\"", name_127, "\">", body_131, "</function_response>")));
    return out.join("");
  };
  render_function_responses_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_136 = k.caller;
    let content_134 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    let names_135 = p.length > 1 ? p[1] : "names" in k ? k["names"] : undefined;
    let items_137 = items_0;
    let ns_resp_138 = ns_resp_0;
    if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_134)) : v)(((v) => J.t(v) ? !J.t(J.test("string", content_134)) : v)(J.test("iterable", content_134))))) {
      items_137 = content_134;
    } else if (J.t((content_134 === null))) {
      items_137 = [];
    } else {
      items_137 = [content_134];
    }
    if (J.t((!J.eq(J.filter("length", items_137), J.filter("length", names_135))))) {
      out.push(J.str(J.call(J.raise_exception, J.concat("FR items count ", J.filter("length", items_137), " != preceding tool calls count ", J.filter("length", names_135)))));
    }
    ns_resp_138 = J.call(J.namespace, J.kw({"blocks": []}));
    {
      let _items27 = J.iter(J.call(J.range, J.filter("length", items_137)));
      const _loop27 = J.loop(_items27);
      for (let _i27 = 0; _i27 < _items27.length; _i27++) {
        _loop27.index0 = _i27; const _it27 = _items27[_i27]; let idx_139 = _it27;
        J.setattr(ns_resp_138, "blocks", J.add(J.attr(ns_resp_138, "blocks"), [J.call(render_function_response_0, J.item(names_135, idx_139), J.item(items_137, idx_139))]));
      }
    }
    out.push(J.str(J.filter("join", J.attr(ns_resp_138, "blocks"), "\n")));
    return out.join("");
  };
  if (J.t(((v) => J.t(v) ? !J.t((current_date_0 === null)) : v)((current_date_0 !== undefined)))) {
    devsystem_date_0 = current_date_0;
  } else if (J.t((J.strftime_now !== undefined))) {
    now_0 = J.call(J.attr(J.call(J.strftime_now, "%d.%m.%Y %w"), "split"), " ");
    weekdays_0 = ["\u0412\u043e\u0441\u043a\u0440\u0435\u0441\u0435\u043d\u044c\u0435", "\u041f\u043e\u043d\u0435\u0434\u0435\u043b\u044c\u043d\u0438\u043a", "\u0412\u0442\u043e\u0440\u043d\u0438\u043a", "\u0421\u0440\u0435\u0434\u0430", "\u0427\u0435\u0442\u0432\u0435\u0440\u0433", "\u041f\u044f\u0442\u043d\u0438\u0446\u0430", "\u0421\u0443\u0431\u0431\u043e\u0442\u0430"];
    devsystem_date_0 = J.concat(J.item(now_0, 0), ", ", J.item(weekdays_0, J.filter("int", J.item(now_0, 1))));
  } else {
    devsystem_date_0 = "";
  }
  DEVSYSTEM_0 = J.concat("\u0412\u044b\u0437\u043e\u0432 \u0444\u0443\u043d\u043a\u0446\u0438\u0439: \u043f\u043e\u0441\u043b\u0435\u0434\u043e\u0432\u0430\u0442\u0435\u043b\u044c\u043d\u044b\u0439\n\u0411\u0435\u0437\u043e\u043f\u0430\u0441\u043d\u043e\u0441\u0442\u044c: \u0441\u043e\u043e\u0442\u0432\u0435\u0442\u0441\u0442\u0432\u0443\u0435\u0442 \u0437\u0430\u043a\u043e\u043d\u043e\u0434\u0430\u0442\u0435\u043b\u044c\u0441\u0442\u0432\u0443 \u0420\u0424.\n\u0422\u0435\u043a\u0443\u0449\u0430\u044f \u0434\u0430\u0442\u0430: ", devsystem_date_0, "\n\u041e\u0433\u0440\u0430\u043d\u0438\u0447\u0435\u043d\u0438\u0435 \u0437\u043d\u0430\u043d\u0438\u0439: \u0414\u0435\u043a\u0430\u0431\u0440\u044c, 2025.\n\u0422\u044b \u0441\u0434\u0435\u043b\u0430\u043d \u043d\u0430 \u0431\u0430\u0437\u0435 \u043d\u0435\u0439\u0440\u043e\u0441\u0435\u0442\u0438 GigaChat.");
  add_tokens_0 = J.call(J.namespace, J.kw({"role_sep": "<|role_sep|>\n", "message_sep": "<|message_sep|>\n\n", "file_start": "<|file|>", "file_end": "<|/file|>", "image": "[image_token]", "audio": "[audio_token]", "video": "[video_image_token]", "video_audio": "[video_audio_token]"}));
  if (J.t(tools_0)) {
    ns_0 = J.call(J.namespace, J.kw({"id2desc_tools_pairs": [], "name2desc_tools_pairs": []}));
    {
      let _items28 = J.iter(tools_0);
      const _loop28 = J.loop(_items28);
      for (let _i28 = 0; _i28 < _items28.length; _i28++) {
        _loop28.index0 = _i28; const _it28 = _items28[_i28]; let item_140 = _it28;
        let id_key_141 = id_key_0;
        let name_key_142 = name_key_0;
        item_140 = (J.t((J.has("function", item_140))) ? J.item(item_140, "function") : item_140);
        id_key_141 = (J.t((J.attr(item_140, "id") !== undefined)) ? J.attr(item_140, "id") : J.attr(item_140, "name"));
        name_key_142 = J.attr(item_140, "name");
        J.setattr(ns_0, "id2desc_tools_pairs", J.add(J.attr(ns_0, "id2desc_tools_pairs"), [[id_key_141, item_140]]));
        J.setattr(ns_0, "name2desc_tools_pairs", J.add(J.attr(ns_0, "name2desc_tools_pairs"), [[name_key_142, item_140]]));
      }
    }
    FUNCTION_ID2DESCRIPTION_0 = J.call(J.attr(J.dict, "from_keys"), J.attr(ns_0, "id2desc_tools_pairs"));
    FUNCTION_NAME2DESCRIPTION_0 = J.call(J.attr(J.dict, "from_keys"), J.attr(ns_0, "name2desc_tools_pairs"));
  } else {
    FUNCTION_ID2DESCRIPTION_0 = ({});
    FUNCTION_NAME2DESCRIPTION_0 = ({});
  }
  if (J.t(!J.t((reasoning_0 !== undefined)))) {
    reasoning_0 = false;
  }
  if (J.t(!J.t((use_devsystem_0 !== undefined)))) {
    use_devsystem_0 = true;
  }
  if (J.t(!J.t((use_suggester_0 !== undefined)))) {
    use_suggester_0 = true;
  }
  if (J.t(!J.t((use_system_0 !== undefined)))) {
    use_system_0 = true;
  }
  if (J.t(!J.t((drop_history_thinking_0 !== undefined)))) {
    drop_history_thinking_0 = true;
  }
  ns_history_0 = J.call(J.namespace, J.kw({"last_user_idx": J.neg(1)}));
  {
    let _items29 = J.iter(messages_0);
    const _loop29 = J.loop(_items29);
    for (let _i29 = 0; _i29 < _items29.length; _i29++) {
      _loop29.index0 = _i29; const _it29 = _items29[_i29]; let m_143 = _it29;
      if (J.t((J.eq(J.item(m_143, "role"), "user")))) {
        J.setattr(ns_history_0, "last_user_idx", J.attr(_loop29, "index0"));
      }
    }
  }
  ns_roles_0 = J.call(J.namespace, J.kw({"current_assistant_role": "reasoning"}));
  ns_role_presence_0 = J.call(J.namespace, J.kw({"has_available_functions": false, "has_function_descriptions": false, "has_devsystem": false}));
  {
    let _items30 = J.iter(messages_0);
    const _loop30 = J.loop(_items30);
    for (let _i30 = 0; _i30 < _items30.length; _i30++) {
      _loop30.index0 = _i30; const _it30 = _items30[_i30]; let message_144 = _it30;
      if (J.t((J.eq(J.item(message_144, "role"), "available functions")))) {
        J.setattr(ns_role_presence_0, "has_available_functions", true);
      }
      if (J.t((J.eq(J.item(message_144, "role"), "function descriptions")))) {
        J.setattr(ns_role_presence_0, "has_function_descriptions", true);
      }
      if (J.t((J.has(J.item(message_144, "role"), ["developer system", "developer_system"])))) {
        J.setattr(ns_role_presence_0, "has_devsystem", true);
      }
    }
  }
  out.push(J.str(bos_token_0));
  if (J.t(((v) => J.t(v) ? use_devsystem_0 : v)(!J.t(J.attr(ns_role_presence_0, "has_devsystem"))))) {
    devsystem_content_0 = (J.t((default_devsystem_0 !== undefined)) ? J.call(prepare_devsystem_0, default_devsystem_0, add_tokens_0) : J.call(prepare_devsystem_0, DEVSYSTEM_0, add_tokens_0));
    out.push(J.str(J.call(render_role_message_0, ({"role": "developer system", "content": devsystem_content_0}))));
  } else if (J.t(((v) => J.t(v) ? !J.t(use_devsystem_0) : v)(J.attr(ns_role_presence_0, "has_devsystem")))) {
    messages_0 = J.slice(messages_0, 1, undefined, undefined);
  } else if (J.t(((v) => J.t(v) ? use_devsystem_0 : v)(J.attr(ns_role_presence_0, "has_devsystem")))) {
    devsystem_content_0 = J.call(prepare_devsystem_0, J.item(J.item(messages_0, 0), "content"), add_tokens_0);
    out.push(J.str(J.call(render_role_message_0, ({"role": "developer system", "content": devsystem_content_0}))));
    messages_0 = J.slice(messages_0, 1, undefined, undefined);
  }
  if (J.t(((v) => J.t(v) ? (J.eq(J.item(J.item(messages_0, 0), "role"), "system")) : v)(messages_0))) {
    out.push(J.str(J.call(render_role_message_0, J.item(messages_0, 0))));
    messages_0 = J.slice(messages_0, 1, undefined, undefined);
  } else if (J.t(use_system_0)) {
    out.push(J.str(J.call(render_role_message_0, ({"role": "system", "content": ""}))));
  }
  ns_state_0 = J.call(J.namespace, J.kw({"skip_remaining": 0, "previous_tool_names": [], "emitted_auto_fd": false}));
  {
    let _items31 = J.iter(messages_0);
    const _loop31 = J.loop(_items31);
    for (let _i31 = 0; _i31 < _items31.length; _i31++) {
      _loop31.index0 = _i31; const _it31 = _items31[_i31]; let message_145 = _it31;
      let ns_fr_146 = ns_fr_0;
      let _c0_147 = _c0_0;
      let fr_body_148 = fr_body_0;
      let added_files_149 = added_files_0;
      let ns_think_150 = ns_think_0;
      let ns_inline_151 = ns_inline_0;
      let ns_la_152 = ns_la_0;
      let ns_combined_153 = ns_combined_0;
      let ns_text_154 = ns_text_0;
      let ns_parts_155 = ns_parts_0;
      let gcml_block_156 = gcml_block_0;
      let ns_names_update_157 = ns_names_update_0;
      let composite_content_158 = composite_content_0;
      let last_effective_idx_159 = last_effective_idx_0;
      let is_final_assistant_160 = is_final_assistant_0;
      if (J.t((J.gt(J.attr(ns_state_0, "skip_remaining"), 0)))) {
        J.setattr(ns_state_0, "skip_remaining", J.sub(J.attr(ns_state_0, "skip_remaining"), 1));
      } else if (J.t((J.has(J.item(message_145, "role"), ["reasoning", "assistant reasoning", "assistant thinking"])))) {
        out.push(J.str(J.call(J.raise_exception, "chatml v5: standalone 'reasoning' / 'assistant reasoning' / 'assistant thinking' role is not supported. Put reasoning text into assistant.reasoning_content on the corresponding assistant message instead.")));
      } else if (J.t((J.eq(J.item(message_145, "role"), "available functions")))) {
        out.push(J.str(J.call(render_role_message_0, message_145)));
      } else if (J.t((J.eq(J.item(message_145, "role"), "function descriptions")))) {
        out.push(J.str(J.call(render_function_descriptions_0, message_145)));
      } else if (J.t((J.has(J.item(message_145, "role"), ["function call", "reasoning function call"])))) {
        out.push(J.str(J.call(J.raise_exception, J.concat("v5: encountered orphan '", J.item(message_145, "role"), "' role without a preceding 'assistant' message. v5 layout requires FC to follow assistant."))));
      } else if (J.t((J.has(J.item(message_145, "role"), ["function result", "function results", "tool", "function"])))) {
        if (J.t(!J.t(J.attr(ns_state_0, "previous_tool_names")))) {
          out.push(J.str(J.call(J.raise_exception, "v5: 'function result' without preceding tool calls \u2014 no names available for rendering.")));
        }
        ns_fr_146 = J.call(J.namespace, J.kw({"items": [], "skip": 0, "stopped": false}));
        _c0_147 = J.item(message_145, "content");
        if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", _c0_147)) : v)(((v) => J.t(v) ? !J.t(J.test("string", _c0_147)) : v)(J.test("iterable", _c0_147))))) {
          {
            let _items32 = J.iter(_c0_147);
            const _loop32 = J.loop(_items32);
            for (let _i32 = 0; _i32 < _items32.length; _i32++) {
              _loop32.index0 = _i32; const _it32 = _items32[_i32]; let it_161 = _it32;
              J.setattr(ns_fr_146, "items", J.add(J.attr(ns_fr_146, "items"), [it_161]));
            }
          }
        } else {
          J.setattr(ns_fr_146, "items", J.add(J.attr(ns_fr_146, "items"), [_c0_147]));
        }
        {
          let _items33 = J.iter(J.call(J.range, J.add(J.attr(_loop31, "index0"), 1), J.filter("length", messages_0)));
          const _loop33 = J.loop(_items33);
          for (let _i33 = 0; _i33 < _items33.length; _i33++) {
            _loop33.index0 = _i33; const _it33 = _items33[_i33]; let k_162 = _it33;
            let _ck_163 = _ck_0;
            if (J.t(!J.t(J.attr(ns_fr_146, "stopped")))) {
              if (J.t((J.has(J.item(J.item(messages_0, k_162), "role"), ["function result", "function results", "tool", "function"])))) {
                _ck_163 = J.item(J.item(messages_0, k_162), "content");
                if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", _ck_163)) : v)(((v) => J.t(v) ? !J.t(J.test("string", _ck_163)) : v)(J.test("iterable", _ck_163))))) {
                  {
                    let _items34 = J.iter(_ck_163);
                    const _loop34 = J.loop(_items34);
                    for (let _i34 = 0; _i34 < _items34.length; _i34++) {
                      _loop34.index0 = _i34; const _it34 = _items34[_i34]; let it_164 = _it34;
                      J.setattr(ns_fr_146, "items", J.add(J.attr(ns_fr_146, "items"), [it_164]));
                    }
                  }
                } else {
                  J.setattr(ns_fr_146, "items", J.add(J.attr(ns_fr_146, "items"), [_ck_163]));
                }
                J.setattr(ns_fr_146, "skip", J.add(J.attr(ns_fr_146, "skip"), 1));
              } else {
                J.setattr(ns_fr_146, "stopped", true);
              }
            }
          }
        }
        J.setattr(ns_state_0, "skip_remaining", J.attr(ns_fr_146, "skip"));
        fr_body_148 = J.call(render_function_responses_0, J.attr(ns_fr_146, "items"), J.attr(ns_state_0, "previous_tool_names"));
        out.push(J.str(J.call(render_role_message_0, ({"role": "function result", "content": fr_body_148}))));
        if (J.t(((v) => J.t(v) ? use_suggester_0 : v)(!J.t(J.attr(ns_role_presence_0, "has_available_functions"))))) {
          if (J.t(((v) => J.t(v) ? J.attr(message_145, "functions") : v)((J.attr(message_145, "functions") !== undefined)))) {
            out.push(J.str(J.call(render_role_message_0, ({"role": "available functions", "content": J.attr(message_145, "functions")}))));
          } else {
            out.push(J.str(J.call(render_role_message_0, ({"role": "available functions", "content": ((v) => J.t(v) ? v : [])(J.filter("list", J.call(J.attr(FUNCTION_NAME2DESCRIPTION_0, "keys"))))}))));
          }
        }
      } else if (J.t((J.eq(J.item(message_145, "role"), "user")))) {
        if (J.t(((v) => J.t(v) ? !J.t(J.attr(ns_state_0, "emitted_auto_fd")) : v)(((v) => J.t(v) ? tools_0 : v)(!J.t(J.attr(ns_role_presence_0, "has_function_descriptions")))))) {
          out.push(J.str(J.call(render_function_descriptions_0, ({"role": "function descriptions", "function_descriptions": J.filter("list", J.call(J.attr(FUNCTION_ID2DESCRIPTION_0, "keys")))}))));
          J.setattr(ns_state_0, "emitted_auto_fd", true);
        }
        if (J.t(J.call(is_content_parts_0, J.item(message_145, "content")))) {
          added_files_149 = J.call(render_content_parts_0, J.item(message_145, "content"), add_tokens_0, J.kw({"files_only": true}));
          if (J.t((!J.eq(added_files_149, "[]")))) {
            out.push(J.str(J.call(render_role_message_0, ({"role": "added files", "content": added_files_149}))));
          }
        }
        out.push(J.str(J.call(render_role_message_0, message_145, J.kw({"role": "user"}))));
        J.setattr(ns_roles_0, "current_assistant_role", "reasoning");
        if (J.t(((v) => J.t(v) ? use_suggester_0 : v)(!J.t(J.attr(ns_role_presence_0, "has_available_functions"))))) {
          if (J.t(((v) => J.t(v) ? J.attr(message_145, "functions") : v)((J.attr(message_145, "functions") !== undefined)))) {
            out.push(J.str(J.call(render_role_message_0, ({"role": "available functions", "content": J.attr(message_145, "functions")}))));
          } else {
            out.push(J.str(J.call(render_role_message_0, ({"role": "available functions", "content": ((v) => J.t(v) ? v : [])(J.filter("list", J.call(J.attr(FUNCTION_NAME2DESCRIPTION_0, "keys"))))}))));
          }
        }
      } else if (J.t((J.eq(J.item(message_145, "role"), "assistant")))) {
        ns_think_150 = J.call(J.namespace, J.kw({"text": "", "present": false}));
        if (J.t(((v) => J.t(v) ? !J.t((J.attr(message_145, "reasoning_content") === null)) : v)((J.attr(message_145, "reasoning_content") !== undefined)))) {
          if (J.t(((v) => J.t(v) ? (J.lt(J.attr(_loop31, "index0"), J.attr(ns_history_0, "last_user_idx"))) : v)(drop_history_thinking_0))) {
          } else {
            J.setattr(ns_think_150, "text", J.attr(message_145, "reasoning_content"));
            J.setattr(ns_think_150, "present", true);
          }
        }
        if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(ns_think_150, "text"))) : v)(((v) => J.t(v) ? J.attr(ns_think_150, "text") : v)(J.attr(ns_think_150, "present"))))) {
          J.setattr(ns_think_150, "text", J.filter("tojson", J.attr(ns_think_150, "text"), J.kw({"ensure_ascii": false})));
        }
        ns_inline_151 = J.call(J.namespace, J.kw({"tool_calls": []}));
        if (J.t(((v) => J.t(v) ? J.attr(message_145, "tool_calls") : v)((J.attr(message_145, "tool_calls") !== undefined)))) {
          {
            let _items35 = J.iter(J.attr(message_145, "tool_calls"));
            const _loop35 = J.loop(_items35);
            for (let _i35 = 0; _i35 < _items35.length; _i35++) {
              _loop35.index0 = _i35; const _it35 = _items35[_i35]; let tc_165 = _it35;
              J.setattr(ns_inline_151, "tool_calls", J.add(J.attr(ns_inline_151, "tool_calls"), [tc_165]));
            }
          }
        } else if (J.t(((v) => J.t(v) ? J.attr(message_145, "function_call") : v)((J.attr(message_145, "function_call") !== undefined)))) {
          J.setattr(ns_inline_151, "tool_calls", J.add(J.attr(ns_inline_151, "tool_calls"), [J.attr(message_145, "function_call")]));
        }
        ns_la_152 = J.call(J.namespace, J.kw({"tool_calls": [], "skip_count": 0, "stopped": false}));
        {
          let _items36 = J.iter(J.call(J.range, J.add(J.attr(_loop31, "index0"), 1), J.filter("length", messages_0)));
          const _loop36 = J.loop(_items36);
          for (let _i36 = 0; _i36 < _items36.length; _i36++) {
            _loop36.index0 = _i36; const _it36 = _items36[_i36]; let k_166 = _it36;
            let fc_content_167 = fc_content_0;
            if (J.t(!J.t(J.attr(ns_la_152, "stopped")))) {
              if (J.t((J.eq(J.item(J.item(messages_0, k_166), "role"), "function call")))) {
                fc_content_167 = J.item(J.item(messages_0, k_166), "content");
                if (J.t(J.test("mapping", fc_content_167))) {
                  J.setattr(ns_la_152, "tool_calls", J.add(J.attr(ns_la_152, "tool_calls"), [fc_content_167]));
                } else if (J.t(((v) => J.t(v) ? !J.t(J.test("string", fc_content_167)) : v)(J.test("iterable", fc_content_167)))) {
                  {
                    let _items37 = J.iter(fc_content_167);
                    const _loop37 = J.loop(_items37);
                    for (let _i37 = 0; _i37 < _items37.length; _i37++) {
                      _loop37.index0 = _i37; const _it37 = _items37[_i37]; let c_168 = _it37;
                      J.setattr(ns_la_152, "tool_calls", J.add(J.attr(ns_la_152, "tool_calls"), [c_168]));
                    }
                  }
                }
                J.setattr(ns_la_152, "skip_count", J.add(J.attr(ns_la_152, "skip_count"), 1));
              } else {
                J.setattr(ns_la_152, "stopped", true);
              }
            }
          }
        }
        ns_combined_153 = J.call(J.namespace, J.kw({"calls": []}));
        {
          let _items38 = J.iter(J.attr(ns_inline_151, "tool_calls"));
          const _loop38 = J.loop(_items38);
          for (let _i38 = 0; _i38 < _items38.length; _i38++) {
            _loop38.index0 = _i38; const _it38 = _items38[_i38]; let tc_169 = _it38;
            J.setattr(ns_combined_153, "calls", J.add(J.attr(ns_combined_153, "calls"), [tc_169]));
          }
        }
        {
          let _items39 = J.iter(J.attr(ns_la_152, "tool_calls"));
          const _loop39 = J.loop(_items39);
          for (let _i39 = 0; _i39 < _items39.length; _i39++) {
            _loop39.index0 = _i39; const _it39 = _items39[_i39]; let tc_170 = _it39;
            J.setattr(ns_combined_153, "calls", J.add(J.attr(ns_combined_153, "calls"), [tc_170]));
          }
        }
        J.setattr(ns_state_0, "skip_remaining", J.attr(ns_la_152, "skip_count"));
        ns_text_154 = J.call(J.namespace, J.kw({"value": (J.t(!J.t((J.attr(message_145, "content") === null))) ? J.attr(message_145, "content") : "")}));
        if (J.t(!J.t(J.test("string", J.attr(ns_text_154, "value"))))) {
          J.setattr(ns_text_154, "value", J.filter("tojson", J.attr(ns_text_154, "value"), J.kw({"ensure_ascii": false})));
        }
        ns_parts_155 = J.call(J.namespace, J.kw({"blocks": []}));
        if (J.t(J.attr(ns_think_150, "present"))) {
          J.setattr(ns_parts_155, "blocks", J.add(J.attr(ns_parts_155, "blocks"), [J.concat("<think>", J.attr(ns_think_150, "text"), "</think>")]));
        }
        if (J.t(J.attr(ns_text_154, "value"))) {
          J.setattr(ns_parts_155, "blocks", J.add(J.attr(ns_parts_155, "blocks"), [J.attr(ns_text_154, "value")]));
        }
        if (J.t(J.attr(ns_combined_153, "calls"))) {
          gcml_block_156 = J.call(render_gcml_tool_calls_0, J.attr(ns_combined_153, "calls"));
          J.setattr(ns_parts_155, "blocks", J.add(J.attr(ns_parts_155, "blocks"), [gcml_block_156]));
          ns_names_update_157 = J.call(J.namespace, J.kw({"items": []}));
          {
            let _items40 = J.iter(J.attr(ns_combined_153, "calls"));
            const _loop40 = J.loop(_items40);
            for (let _i40 = 0; _i40 < _items40.length; _i40++) {
              _loop40.index0 = _i40; const _it40 = _items40[_i40]; let c_171 = _it40;
              let inner_172 = inner_0;
              inner_172 = (J.t((J.attr(c_171, "function") !== undefined)) ? J.attr(c_171, "function") : c_171);
              J.setattr(ns_names_update_157, "items", J.add(J.attr(ns_names_update_157, "items"), [J.item(inner_172, "name")]));
            }
          }
          J.setattr(ns_state_0, "previous_tool_names", J.attr(ns_names_update_157, "items"));
        }
        if (J.t(((v) => J.t(v) ? !J.t(J.attr(ns_combined_153, "calls")) : v)(((v) => J.t(v) ? !J.t(J.attr(ns_text_154, "value")) : v)(J.attr(ns_think_150, "present"))))) {
          out.push(J.str(J.call(J.raise_exception, "chatml v5: assistant turn must not contain only <think>...</think>. Add response text and/or tool_calls.")));
        }
        composite_content_158 = J.filter("join", J.attr(ns_parts_155, "blocks"), "\n\n");
        J.setattr(ns_roles_0, "current_assistant_role", "assistant");
        last_effective_idx_159 = J.add(J.attr(_loop31, "index0"), J.attr(ns_la_152, "skip_count"));
        is_final_assistant_160 = ((v) => J.t(v) ? !J.t(add_generation_prompt_0) : v)((J.eq(last_effective_idx_159, J.sub(J.filter("length", messages_0), 1))));
        out.push(J.str(J.call(render_role_message_0, ({"role": "assistant", "content": composite_content_158}), J.kw({"add_message_sep_token": false}))));
        if (J.t(is_final_assistant_160)) {
          out.push(J.str(eos_token_0));
        } else {
          out.push(J.str(J.attr(add_tokens_0, "message_sep")));
        }
      } else if (J.t((J.eq(J.item(message_145, "role"), "user_memory")))) {
        out.push(J.str(J.call(render_role_message_0, message_145, J.kw({"role": "user memory"}))));
      } else {
        out.push(J.str(J.call(render_role_message_0, message_145)));
      }
      if (J.t(((v) => J.t(v) ? (!J.has(J.item(message_145, "role"), ["assistant", "function call", "reasoning", "assistant reasoning", "assistant thinking", "reasoning function call"])) : v)(((v) => J.t(v) ? add_generation_prompt_0 : v)(J.attr(_loop31, "last"))))) {
        if (J.t(reasoning_0)) {
          out.push(J.str(J.add(J.add("assistant", J.attr(add_tokens_0, "role_sep")), "<think>")));
        } else {
          out.push(J.str(J.add("assistant", J.attr(add_tokens_0, "role_sep"))));
        }
      }
    }
  }
  return out.join("");
}
