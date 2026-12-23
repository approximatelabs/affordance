// Converted from the chat template of meta-models/Muse-Glimmer-1.5-30B by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let tools_0 = ctx["tools"] ?? null;
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  let reasoning_effort_0 = ctx["reasoning_effort"];
  let cutoff_date_0 = ctx["cutoff_date"];
  let current_date_0 = ctx["current_date"];
  let reasoning_effort_map_0 = ctx["reasoning_effort_map"];
  let deferred_render_mode_0 = ctx["deferred_render_mode"];
  let esc_0 = ctx["esc"];
  let esc_header_0 = ctx["esc_header"];
  let esc_attr_0 = ctx["esc_attr"];
  let render_content_0 = ctx["render_content"];
  let render_atem_0 = ctx["render_atem"];
  let fn_line_0 = ctx["fn_line"];
  let render_tool_defs_0 = ctx["render_tool_defs"];
  let render_valid_recipients_0 = ctx["render_valid_recipients"];
  let ns_0 = ctx["ns"];
  let sys_0 = ctx["sys"];
  let part_type_0 = ctx["part_type"];
  let args_0 = ctx["args"];
  let desc_0 = ctx["desc"];
  let p_0 = ctx["p"];
  let td_0 = ctx["td"];
  let ns_deferred_0 = ctx["ns_deferred"];
  let ns_desc_0 = ctx["ns_desc"];
  let members_0 = ctx["members"];
  let flags_0 = ctx["flags"];
  let fn_0 = ctx["fn"];
  let d_0 = ctx["d"];
  let mfn_0 = ctx["mfn"];
  let eager_0 = ctx["eager"];
  let rns_0 = ctx["rns"];
  let rt_0 = ctx["rt"];
  let bos_token_0 = ctx["bos_token"];
  let messages_0 = ctx["messages"];
  let response_format_0 = ctx["response_format"];
  let role_0 = ctx["role"];
  let end_token_0 = ctx["end_token"];
  let ts_0 = ctx["ts"];
  let tname_0 = ctx["tname"];
  let tcid_0 = ctx["tcid"];
  let tns_0 = ctx["tns"];
  let reasoning_0 = ctx["reasoning"];
  let body_0 = ctx["body"];
  let recipient_0 = ctx["recipient"];
  let end_turn_0 = ctx["end_turn"];
  tools_0 = J.filter("default", tools_0, null);
  add_generation_prompt_0 = J.filter("default", add_generation_prompt_0, false);
  reasoning_effort_0 = J.filter("default", reasoning_effort_0, "xhigh", true);
  cutoff_date_0 = J.filter("default", cutoff_date_0, "2026-02-28");
  current_date_0 = J.filter("default", current_date_0, (J.t((J.strftime_now !== undefined)) ? J.call(J.strftime_now, "%Y-%m-%d") : null));
  reasoning_effort_map_0 = ({"low": 8, "medium": 32, "high": 256, "xhigh": 512});
  if (J.t(!J.t(((v) => J.t(v) ? (J.has(reasoning_effort_0, reasoning_effort_map_0)) : v)(J.test("string", reasoning_effort_0))))) {
    out.push(J.str(J.call(J.raise_exception, J.concat("Unsupported reasoning_effort: ", reasoning_effort_0, ". Expected one of: low, medium, high, xhigh."))));
  }
  deferred_render_mode_0 = J.filter("default", deferred_render_mode_0, "tool_name_and_description");
  esc_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let value_1 = p.length > 0 ? p[0] : "value" in k ? k["value"] : undefined;
    out.push(J.str(J.filter("replace", J.filter("replace", J.filter("replace", J.filter("string", value_1), "<|", "< |"), "<image>", "< image>"), "<video>", "< video>")));
    return J.join(out);
  };
  esc_header_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_4 = k.caller;
    let value_3 = p.length > 0 ? p[0] : "value" in k ? k["value"] : undefined;
    out.push(J.str(J.filter("replace", J.filter("replace", J.call(esc_0, value_3), "\r", " "), "\n", " ")));
    return J.join(out);
  };
  esc_attr_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_6 = k.caller;
    let value_5 = p.length > 0 ? p[0] : "value" in k ? k["value"] : undefined;
    out.push(J.str(J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.call(esc_header_0, value_5), "&", "&amp;"), "\"", "&quot;"), "'", "&#39;"), "<", "&lt;"), ">", "&gt;")));
    return J.join(out);
  };
  render_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_8 = k.caller;
    let content_7 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    if (J.t(J.test("string", content_7))) {
      out.push(J.str(J.call(esc_0, content_7)));
    } else if (J.t(!J.t((content_7 === null)))) {
      {
        let _items1 = J.iter(content_7);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let part_9 = _it1;
          let part_type_10 = part_type_0;
          part_type_10 = J.call(J.attr(part_9, "get"), "type", "");
          if (J.t((J.has(part_type_10, ["image", "input_image", "image_url"])))) {
            out.push(J.str("<|patch|>"));
          } else if (J.t((J.has(part_type_10, ["video", "input_video", "video_url"])))) {
            out.push(J.str("<|video|>"));
          } else if (J.t((J.has(part_type_10, ["text", "input_text", "output_text"])))) {
            out.push(J.str(J.call(esc_0, J.call(J.attr(part_9, "get"), "text", ""))));
          }
        }
      }
    }
    return J.join(out);
  };
  render_atem_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_12 = k.caller;
    let tc_11 = p.length > 0 ? p[0] : "tc" in k ? k["tc"] : undefined;
    let args_13 = args_0;
    args_13 = J.attr(J.attr(tc_11, "function"), "arguments");
    if (J.t(!J.t(J.test("mapping", args_13)))) {
      out.push(J.str(J.call(J.raise_exception, "This chat template requires tool_call.function.arguments to be a dict (mapping). The jinja sandbox has no JSON parser, so deserialize the arguments string before calling apply_chat_template.")));
    }
    out.push(J.str("<atem:function_calls>\n<atem:invoke name=\""), J.str(J.call(esc_attr_0, J.attr(J.attr(tc_11, "function"), "name"))), J.str("\">\n"));
    {
      let _items2 = J.iter(J.call(J.attr(args_13, "items")));
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let [k_14, v_15] = J.unpack(_it2, 2);
        out.push(J.str("<atem:parameter name=\""), J.str(J.call(esc_attr_0, k_14)), J.str("\">"));
        if (J.t(J.test("boolean", v_15))) {
          if (J.t(v_15)) {
            out.push("true");
          } else {
            out.push("false");
          }
        } else if (J.t((v_15 === null))) {
          out.push("null");
        } else if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.test("string", v_15)) : v)(J.test("iterable", v_15)))(J.test("mapping", v_15)))) {
          out.push(J.str(J.call(esc_0, J.filter("tojson", v_15))));
        } else {
          out.push(J.str(J.call(esc_0, v_15)));
        }
        out.push(J.str("</atem:parameter>\n"));
      }
    }
    out.push(J.str("</atem:invoke>\n</atem:function_calls>"));
    return J.join(out);
  };
  fn_line_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_19 = k.caller;
    let name_16 = p.length > 0 ? p[0] : "name" in k ? k["name"] : undefined;
    let fn_17 = p.length > 1 ? p[1] : "fn" in k ? k["fn"] : undefined;
    let deferred_18 = p.length > 2 ? p[2] : "deferred" in k ? k["deferred"] : undefined;
    let desc_20 = desc_0;
    let p_21 = p_0;
    desc_20 = (J.t(((v) => J.t(v) ? J.attr(fn_17, "description") : v)((J.attr(fn_17, "description") !== undefined))) ? J.attr(fn_17, "description") : "");
    p_21 = (J.t(((v) => J.t(v) ? J.attr(fn_17, "parameters") : v)((J.attr(fn_17, "parameters") !== undefined))) ? J.attr(fn_17, "parameters") : ({}));
    if (J.t(deferred_18)) {
      desc_20 = J.concat((J.t((J.eq(deferred_render_mode_0, "tool_name_only"))) ? "" : J.concat(desc_20, " ")), "[deferred: use tool_search to load full schema]");
      out.push(J.str(J.concat("\n{\"name\": ", J.call(esc_0, J.filter("tojson", name_16)), ", \"description\": ", J.call(esc_0, J.filter("tojson", desc_20)), ", \"defer_loading\": true}")));
    } else {
      if (J.t(((v) => J.t(v) ? (J.eq(J.filter("length", p_21), 0)) : v)(J.test("mapping", p_21)))) {
        p_21 = "{\"type\": \"object\", \"properties\": {}, \"additionalProperties\": false}";
      } else if (J.t(((v) => J.t(v) ? (!J.has("additionalProperties", p_21)) : v)(J.test("mapping", p_21)))) {
        p_21 = J.concat(J.slice(J.filter("tojson", p_21), undefined, J.neg(1), undefined), ", \"additionalProperties\": false}");
      } else {
        p_21 = J.filter("tojson", p_21);
      }
      out.push(J.str(J.concat("\n{\"name\": ", J.call(esc_0, J.filter("tojson", name_16)), ", \"description\": ", J.call(esc_0, J.filter("tojson", desc_20)), ", \"parameters\": ", J.call(esc_0, p_21), "}")));
    }
    return J.join(out);
  };
  render_tool_defs_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_23 = k.caller;
    let tools_22 = p.length > 0 ? p[0] : "tools" in k ? k["tools"] : undefined;
    let td_24 = td_0;
    out.push(J.str("In this environment you have access to a set of tools you can use to answer the user's question.\n\n"), J.str("You can invoke a function by writing a \"<atem:function_calls>\" block like the following:\n"), J.str("<atem:function_calls>\n<atem:invoke name=\"$FUNCTION_NAME\">\n<atem:parameter name=\"$PARAMETER_NAME\">$PARAMETER_VALUE</atem:parameter>\n...\n</atem:invoke>\n</atem:function_calls>\n\n"), J.str("String and scalar parameters should be specified as is, while lists and objects should use JSON format. Note that spaces for string values are not stripped. The output is not expected to be valid XML and is parsed with regular expressions.\n"), J.str("Here are the functions available in JSONSchema format:\n"));
    td_24 = J.call(J.namespace, J.kw({"meta": "", "fns": "", "loose": false}));
    {
      let _items3 = J.iter(tools_22);
      const _loop3 = J.loop(_items3);
      for (let _i3 = 0; _i3 < _items3.length; _i3++) {
        _loop3.index0 = _i3; const _it3 = _items3[_i3]; let tool_25 = _it3;
        let ns_deferred_26 = ns_deferred_0;
        let ns_desc_27 = ns_desc_0;
        let members_28 = members_0;
        let flags_29 = flags_0;
        let fn_30 = fn_0;
        if (J.t(((v) => J.t(v) ? (J.eq(J.attr(tool_25, "type"), "namespace")) : v)((J.attr(tool_25, "type") !== undefined)))) {
          ns_deferred_26 = ((v) => J.t(v) ? J.attr(tool_25, "defer_loading") : v)((J.attr(tool_25, "defer_loading") !== undefined));
          ns_desc_27 = (J.t(((v) => J.t(v) ? J.attr(tool_25, "description") : v)((J.attr(tool_25, "description") !== undefined))) ? J.attr(tool_25, "description") : "");
          members_28 = (J.t(((v) => J.t(v) ? J.attr(tool_25, "tools") : v)((J.attr(tool_25, "tools") !== undefined))) ? J.attr(tool_25, "tools") : []);
          flags_29 = J.call(J.namespace, J.kw({"t": false, "f": false}));
          {
            let _items4 = J.iter(members_28);
            const _loop4 = J.loop(_items4);
            for (let _i4 = 0; _i4 < _items4.length; _i4++) {
              _loop4.index0 = _i4; const _it4 = _items4[_i4]; let m_31 = _it4;
              let d_32 = d_0;
              d_32 = J.attr((J.t((J.attr(m_31, "function") !== undefined)) ? J.attr(m_31, "function") : m_31), "defer_loading");
              J.setattr(flags_29, "t", ((v) => J.t(v) ? v : !J.t(J.test("sameas", d_32, false)))(J.attr(flags_29, "t")));
              J.setattr(flags_29, "f", ((v) => J.t(v) ? v : J.test("sameas", d_32, false))(J.attr(flags_29, "f")));
            }
          }
          if (J.t(ns_deferred_26)) {
            ns_desc_27 = (J.t((J.eq(deferred_render_mode_0, "tool_name_only"))) ? "[deferred: use tool_search to load descriptions and schemas]" : J.concat((J.t(ns_desc_27) ? J.concat(ns_desc_27, " ") : ""), "[deferred: use tool_search to discover functions]"));
          }
          J.setattr(td_24, "meta", J.concat(J.attr(td_24, "meta"), "\n{\"name\": ", J.call(esc_0, J.filter("tojson", J.attr(tool_25, "name"))), ", \"description\": ", J.call(esc_0, J.filter("tojson", ns_desc_27)), (J.t(ns_deferred_26) ? ", \"has_deferred_functions\": true}" : "}")));
          {
            let _items5 = J.iter(members_28);
            const _loop5 = J.loop(_items5);
            for (let _i5 = 0; _i5 < _items5.length; _i5++) {
              _loop5.index0 = _i5; const _it5 = _items5[_i5]; let m_33 = _it5;
              let mfn_34 = mfn_0;
              let eager_35 = eager_0;
              mfn_34 = (J.t((J.attr(m_33, "function") !== undefined)) ? J.attr(m_33, "function") : m_33);
              eager_35 = ((v) => J.t(v) ? J.test("sameas", J.attr(mfn_34, "defer_loading"), false) : v)(((v) => J.t(v) ? (J.attr(mfn_34, "defer_loading") !== undefined) : v)(((v) => J.t(v) ? J.attr(flags_29, "f") : v)(J.attr(flags_29, "t"))));
              if (J.t(((v) => J.t(v) ? v : (J.eq(deferred_render_mode_0, "tool_name_only")))(((v) => J.t(v) ? v : eager_35)(!J.t(ns_deferred_26))))) {
                J.setattr(td_24, "fns", J.concat(J.attr(td_24, "fns"), J.call(fn_line_0, J.concat(J.attr(tool_25, "name"), ".", J.attr(mfn_34, "name")), mfn_34, (J.t(ns_deferred_26) ? !J.t(eager_35) : ((v) => J.t(v) ? J.attr(mfn_34, "defer_loading") : v)((J.attr(mfn_34, "defer_loading") !== undefined))))));
              }
            }
          }
        } else {
          fn_30 = (J.t((J.attr(tool_25, "function") !== undefined)) ? J.attr(tool_25, "function") : tool_25);
          J.setattr(td_24, "meta", J.concat(J.attr(td_24, "meta"), (J.t(J.attr(td_24, "loose")) ? "" : "\n{\"name\": \"\", \"description\": \"\"}")));
          J.setattr(td_24, "loose", true);
          J.setattr(td_24, "fns", J.concat(J.attr(td_24, "fns"), J.call(fn_line_0, J.attr(fn_30, "name"), fn_30, ((v) => J.t(v) ? J.attr(fn_30, "defer_loading") : v)((J.attr(fn_30, "defer_loading") !== undefined)))));
        }
      }
    }
    out.push(J.str(J.concat("// Tool metadata", J.attr(td_24, "meta"), "\n// Function schemas", J.attr(td_24, "fns"))), J.str("\n\n"), J.str("Here are examples of how to call functions in the tool set. To make parallel tool calls, emit each call as its own message (one tool call per message) in consecutive messages, as shown below:\n"), J.str("(If the tool namespace is not specified, invoke the function directly as `example_function_name_1` rather than `example_tool_name_1.example_function_name_1`)\n\n"), J.str("to=example_tool_name_1.example_function_name_1\n\n"), J.str("<atem:function_calls>\n<atem:invoke name=\"example_tool_name_1.example_function_name_1\">\n"), J.str("<atem:parameter name=\"example_parameter_1\">value_1</atem:parameter>\n"), J.str("</atem:invoke>\n</atem:function_calls>\n\n"), J.str("to=example_tool_name_2.example_function_name_2\n\n"), J.str("<atem:function_calls>\n<atem:invoke name=\"example_tool_name_2.example_function_name_2\">\n"), J.str("<atem:parameter name=\"example_parameter_2\">This is the value for the second parameter\nthat can span\n\"multiple\" lines\n</atem:parameter>\n"), J.str("<atem:parameter name=\"example_parameter_3\">value_3</atem:parameter>\n"), J.str("</atem:invoke>\n</atem:function_calls>\n\n"), J.str("Tool Use Constraints:\n"), J.str("You can only invoke one tool call in a single message. To invoke multiple tools in parallel, emit them across separate messages in the same assistant turn, one per message."));
    return J.join(out);
  };
  render_valid_recipients_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_37 = k.caller;
    let tools_36 = p.length > 0 ? p[0] : "tools" in k ? k["tools"] : undefined;
    let rns_38 = rns_0;
    let rt_39 = rt_0;
    rns_38 = J.call(J.namespace, J.kw({"recipients": []}));
    out.push(J.str("Use the appropriate recipient for each message:\n\n"));
    J.setattr(rns_38, "recipients", J.add(J.attr(rns_38, "recipients"), ["\"self\""]));
    out.push(J.str("- \"self\": private reasoning and tool planning.\n"));
    J.setattr(rns_38, "recipients", J.add(J.attr(rns_38, "recipients"), ["\"commentary\""]));
    out.push(J.str("- \"commentary\": user-visible intermediate updates while the assistant will continue working, including messages sent to the user before or between tool calls.\n"));
    if (J.t(tools_36)) {
      rt_39 = J.call(J.namespace, J.kw({"first": null, "names": []}));
      {
        let _items6 = J.iter(tools_36);
        const _loop6 = J.loop(_items6);
        for (let _i6 = 0; _i6 < _items6.length; _i6++) {
          _loop6.index0 = _i6; const _it6 = _items6[_i6]; let tool_40 = _it6;
          if (J.t(((v) => J.t(v) ? (J.eq(J.attr(tool_40, "type"), "namespace")) : v)((J.attr(tool_40, "type") !== undefined)))) {
            J.setattr(rt_39, "names", J.add(J.attr(rt_39, "names"), [J.concat(J.attr(tool_40, "name"), ".*")]));
          } else if (J.t((J.attr(rt_39, "first") === null))) {
            J.setattr(rt_39, "first", J.attr((J.t((J.attr(tool_40, "function") !== undefined)) ? J.attr(tool_40, "function") : tool_40), "name"));
            J.setattr(rt_39, "names", J.add(J.attr(rt_39, "names"), [J.concat("[func_name] (e.g., ", J.attr(rt_39, "first"), ")")]));
          }
        }
      }
      {
        let _items7 = J.iter(J.filter("sort", J.filter("unique", J.attr(rt_39, "names"), J.kw({"case_sensitive": true})), J.kw({"case_sensitive": true})));
        const _loop7 = J.loop(_items7);
        for (let _i7 = 0; _i7 < _items7.length; _i7++) {
          _loop7.index0 = _i7; const _it7 = _items7[_i7]; let name_41 = _it7;
          J.setattr(rns_38, "recipients", J.add(J.attr(rns_38, "recipients"), [J.concat("\"", J.call(esc_header_0, name_41), "\"")]));
        }
      }
      out.push(J.str("- \"tool\" or \"[tool name]\": the name of the tool to call.\n"));
    }
    J.setattr(rns_38, "recipients", J.add(J.attr(rns_38, "recipients"), ["\"user\""]));
    out.push(J.str("- \"user\": messages that end the assistant turn, such as a completed response or clarification question that waits for the user's reply; do not use for pre-tool updates or partial responses.\n"), J.str(J.concat("\n# Valid recipients: ", J.filter("join", J.attr(rns_38, "recipients"), ", "), ".")));
    return J.join(out);
  };
  out.push(J.str(bos_token_0));
  ns_0 = J.call(J.namespace, J.kw({"instructions": null, "rest": messages_0}));
  if (J.t(((v) => J.t(v) ? (J.has(J.item(J.item(messages_0, 0), "role"), ["system", "developer"])) : v)(messages_0))) {
    J.setattr(ns_0, "instructions", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", J.call(render_content_0, J.item(J.item(messages_0, 0), "content")), "Reasoning effort", "Reasoning strength"), "Reasoning Effort", "Reasoning Strength"), "reasoning effort", "reasoning strength"), "REASONING EFFORT", "REASONING STRENGTH"));
    J.setattr(ns_0, "rest", J.slice(messages_0, 1, undefined, undefined));
  }
  sys_0 = J.call(J.namespace, J.kw({"parts": ["You are an open source large language model trained by Meta Superintelligence Labs", J.concat("Knowledge cutoff: ", cutoff_date_0, ".")]}));
  if (J.t(current_date_0)) {
    J.setattr(sys_0, "parts", J.add(J.attr(sys_0, "parts"), [J.concat("Current date: ", current_date_0, ".")]));
  }
  if (J.t(J.attr(ns_0, "instructions"))) {
    J.setattr(sys_0, "parts", J.add(J.attr(sys_0, "parts"), [J.attr(ns_0, "instructions")]));
  }
  if (J.t(tools_0)) {
    J.setattr(sys_0, "parts", J.add(J.attr(sys_0, "parts"), [J.filter("trim", J.call(render_tool_defs_0, tools_0))]));
  }
  if (J.t(((v) => J.t(v) ? J.test("mapping", J.call(J.attr(J.attr(response_format_0, "json_schema"), "get"), "schema")) : v)(((v) => J.t(v) ? J.test("mapping", J.call(J.attr(response_format_0, "get"), "json_schema")) : v)(((v) => J.t(v) ? (J.eq(J.call(J.attr(response_format_0, "get"), "type"), "json_schema")) : v)(((v) => J.t(v) ? J.test("mapping", response_format_0) : v)((response_format_0 !== undefined))))))) {
    J.setattr(sys_0, "parts", J.add(J.attr(sys_0, "parts"), [J.concat("In your final response to the user's latest message the output must adhere to the following json schema: ", J.call(esc_0, J.filter("tojson", J.attr(J.attr(response_format_0, "json_schema"), "schema"))))]));
  }
  if (J.t((!J.has("reasoning strength:", J.filter("lower", (J.t(J.attr(ns_0, "instructions")) ? J.attr(ns_0, "instructions") : "")))))) {
    J.setattr(sys_0, "parts", J.add(J.attr(sys_0, "parts"), [J.concat("Reasoning strength: ", J.item(reasoning_effort_map_0, reasoning_effort_0), ".")]));
  }
  J.setattr(sys_0, "parts", J.add(J.attr(sys_0, "parts"), [J.filter("trim", J.call(render_valid_recipients_0, tools_0))]));
  out.push(J.str(J.concat("<|start|>system<|message|>", J.filter("join", J.attr(sys_0, "parts"), "\n\n"), "<|eot|>")));
  {
    let _items8 = J.iter(J.attr(ns_0, "rest"));
    const _loop8 = J.loop(_items8);
    for (let _i8 = 0; _i8 < _items8.length; _i8++) {
      _loop8.index0 = _i8; const _it8 = _items8[_i8]; let message_42 = _it8;
      let role_43 = role_0;
      let end_token_44 = end_token_0;
      let ts_45 = ts_0;
      let tname_46 = tname_0;
      let tcid_47 = tcid_0;
      let tns_48 = tns_0;
      role_43 = J.item(message_42, "role");
      end_token_44 = (J.t(((v) => J.t(v) ? (J.eq(J.item(J.item(J.attr(ns_0, "rest"), J.add(J.attr(_loop8, "index0"), 1)), "role"), role_43)) : v)(!J.t(J.attr(_loop8, "last")))) ? "<|eom|>" : "<|eot|>");
      if (J.t((J.has(role_43, ["system", "developer"])))) {
        out.push(J.str(J.add(J.add("<|start|>", role_43), "<|message|>")), J.str(J.call(render_content_0, J.item(message_42, "content"))), J.str("<|eot|>"));
      } else if (J.t((J.eq(role_43, "user")))) {
        out.push(J.str("<|start|>user<|message|>"));
        if (J.t(((v) => J.t(v) ? J.call(J.attr(message_42, "get"), "timestamp") : v)(J.call(J.attr(message_42, "get"), "render_timestamp")))) {
          ts_45 = J.item(message_42, "timestamp");
          if (J.t(J.test("string", ts_45))) {
            out.push(J.str(J.concat("[", J.call(esc_header_0, ts_45), "] ")));
          } else if (J.t((J.attr(ts_45, "strftime") !== undefined))) {
            out.push(J.str(J.concat("[", J.filter("trim", J.call(J.attr(ts_45, "strftime"), "%a %Y-%m-%d %H:%M %Z")), "] ")));
          }
        }
        out.push(J.str(J.call(render_content_0, J.item(message_42, "content"))), J.str("<|eot|>"));
      } else if (J.t((J.eq(role_43, "tool")))) {
        tname_46 = J.call(J.attr(message_42, "get"), "name");
        if (J.t(!J.t(tname_46))) {
          tcid_47 = J.call(J.attr(message_42, "get"), "tool_call_id");
          tns_48 = J.call(J.namespace, J.kw({"name": (J.t(tcid_47) ? tcid_47 : "")}));
          {
            let _items9 = J.iter(messages_0);
            const _loop9 = J.loop(_items9);
            for (let _i9 = 0; _i9 < _items9.length; _i9++) {
              _loop9.index0 = _i9; const _it9 = _items9[_i9]; let m_49 = _it9;
              if (J.t(J.call(J.attr(m_49, "get"), "tool_calls"))) {
                {
                  let _items10 = J.iter(J.item(m_49, "tool_calls"));
                  const _loop10 = J.loop(_items10);
                  for (let _i10 = 0; _i10 < _items10.length; _i10++) {
                    _loop10.index0 = _i10; const _it10 = _items10[_i10]; let tc_50 = _it10;
                    if (J.t(((v) => J.t(v) ? (J.eq(J.attr(tc_50, "id"), tcid_47)) : v)(((v) => J.t(v) ? (J.attr(tc_50, "id") !== undefined) : v)(!J.t((tcid_47 === null)))))) {
                      J.setattr(tns_48, "name", J.attr(J.attr(tc_50, "function"), "name"));
                    }
                  }
                }
              }
            }
          }
          tname_46 = J.attr(tns_48, "name");
        }
        if (J.t(!J.t(tname_46))) {
          out.push(J.str(J.call(J.raise_exception, "tool message has no name and no matching tool_call_id")));
        }
        out.push(J.str("<|start|>tool "), J.str(J.call(esc_header_0, tname_46)), J.str("<|message|><tool_output name=\""), J.str(J.call(esc_attr_0, tname_46)), J.str("\">\n"), J.str(J.call(render_content_0, J.item(message_42, "content"))), J.str("\n</tool_output><|eot|>"));
      } else if (J.t((J.eq(role_43, "assistant")))) {
        {
          reasoning_0 = ((v) => J.t(v) ? v : J.call(J.attr(message_42, "get"), "reasoning"))(J.call(J.attr(message_42, "get"), "reasoning_content"));
          if (J.t(reasoning_0)) {
            out.push(J.str("<|start|>assistant to=self<|message|>"), J.str(J.call(esc_0, reasoning_0)), J.str("<|eom|>"));
          }
          body_0 = J.call(render_content_0, J.call(J.attr(message_42, "get"), "content"));
          if (J.t(J.call(J.attr(message_42, "get"), "tool_calls"))) {
            if (J.t(body_0)) {
              out.push(J.str(J.add(J.add("<|start|>assistant to=commentary<|message|>", body_0), "<|eom|>")));
            }
            {
              let _items11 = J.iter(J.item(message_42, "tool_calls"));
              const _loop11 = J.loop(_items11);
              for (let _i11 = 0; _i11 < _items11.length; _i11++) {
                _loop11.index0 = _i11; const _it11 = _items11[_i11]; let tc_51 = _it11;
                out.push(J.str("<|start|>assistant to="), J.str(J.call(esc_header_0, J.attr(J.attr(tc_51, "function"), "name"))), J.str("<|message|>"), J.str(J.call(render_atem_0, tc_51)), J.str((J.t(J.attr(_loop11, "last")) ? end_token_44 : "<|eom|>")));
              }
            }
          } else if (J.t(((v) => J.t(v) ? v : !J.t(reasoning_0))(body_0))) {
            recipient_0 = ((v) => J.t(v) ? v : "user")(J.call(J.attr(message_42, "get"), "recipient"));
            if (J.t((J.eq(recipient_0, "user")))) {
              end_turn_0 = true;
            } else if (J.t((J.has(recipient_0, ["self", "commentary"])))) {
              end_turn_0 = false;
            } else if (J.t(!J.t((J.call(J.attr(message_42, "get"), "end_turn") === null)))) {
              end_turn_0 = J.call(J.attr(message_42, "get"), "end_turn");
            } else {
              end_turn_0 = false;
            }
            out.push(J.str("<|start|>assistant to="), J.str(J.call(esc_header_0, recipient_0)), J.str("<|message|>"), J.str(body_0), J.str((J.t(end_turn_0) ? "<|eot|>" : "<|eom|>")));
          }
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|start|>assistant"));
  }
  return J.join(out);
}
