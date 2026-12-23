// Converted from the chat template of GeneralReasoning/Relic-Y2K-20B-Chat by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let xml_tag_ok_0 = ctx["xml_tag_ok"];
  let xml_escape_0 = ctx["xml_escape"];
  let xml_quoteattr_0 = ctx["xml_quoteattr"];
  let xml_enc_0 = ctx["xml_enc"];
  let render_extra_keys_0 = ctx["render_extra_keys"];
  let ns_0 = ctx["ns"];
  let system_0 = ctx["system"];
  let s_0 = ctx["s"];
  let t_0 = ctx["t"];
  let d_0 = ctx["d"];
  let messages_0 = ctx["messages"];
  let tools_0 = ctx["tools"] ?? null;
  let fn_0 = ctx["fn"];
  let params_0 = ctx["params"];
  let reasoning_0 = ctx["reasoning"];
  let content_0 = ctx["content"];
  let f_0 = ctx["f"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  xml_tag_ok_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let k_1 = p.length > 0 ? p[0] : "k" in k ? k["k"] : undefined;
    let s_3 = s_0;
    let t_4 = t_0;
    s_3 = (J.t(J.call(J.attr(k_1, "endswith"), "\n")) ? J.slice(k_1, undefined, J.neg(1), undefined) : k_1);
    t_4 = J.call(J.namespace, J.kw({"ok": ((v) => J.t(v) ? (J.has(J.item(s_3, 0), "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_")) : v)((J.gt(J.filter("length", s_3), 0)))}));
    {
      let _items1 = J.iter(J.slice(s_3, 1, undefined, undefined));
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let ch_5 = _it1;
        if (J.t(!J.t(((v) => J.t(v) ? v : (J.has(ch_5, "_.-")))(J.call(J.attr(ch_5, "isalnum")))))) {
          J.setattr(t_4, "ok", false);
        }
      }
    }
    out.push(J.str((J.t(J.attr(t_4, "ok")) ? "y" : "")));
    return J.join(out);
  };
  xml_escape_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_7 = k.caller;
    let s_6 = p.length > 0 ? p[0] : "s" in k ? k["s"] : undefined;
    out.push(J.str(J.filter("replace", J.filter("replace", J.filter("replace", s_6, "&", "&amp;"), ">", "&gt;"), "<", "&lt;")));
    return J.join(out);
  };
  xml_quoteattr_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_9 = k.caller;
    let s_8 = p.length > 0 ? p[0] : "s" in k ? k["s"] : undefined;
    let d_10 = d_0;
    d_10 = J.filter("replace", J.filter("replace", J.filter("replace", J.call(xml_escape_0, s_8), "\n", "&#10;"), "\r", "&#13;"), "\t", "&#9;");
    if (J.t(((v) => J.t(v) ? (J.has("'", d_10)) : v)((J.has("\"", d_10))))) {
      out.push(J.str(J.concat("\"", J.filter("replace", d_10, "\"", "&quot;"), "\"")));
    } else if (J.t((J.has("\"", d_10)))) {
      out.push(J.str(J.concat("'", d_10, "'")));
    } else {
      out.push(J.str(J.concat("\"", d_10, "\"")));
    }
    return J.join(out);
  };
  xml_enc_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_13 = k.caller;
    let v_11 = p.length > 0 ? p[0] : "v" in k ? k["v"] : undefined;
    let call_12 = p.length > 1 ? p[1] : "call" in k ? k["call"] : undefined;
    if (J.t(J.test("mapping", v_11))) {
      out.push(J.str((J.t(call_12) ? "<object>" : "")));
      {
        let _items2 = J.iter(J.filter("items", v_11));
        const _loop2 = J.loop(_items2);
        for (let _i2 = 0; _i2 < _items2.length; _i2++) {
          _loop2.index0 = _i2; const _it2 = _items2[_i2]; let [k_14, x_15] = J.unpack(_it2, 2);
          if (J.t(J.call(xml_tag_ok_0, J.filter("string", k_14)))) {
            out.push(J.str(J.concat("<", k_14, ">", J.call(xml_enc_0, x_15, call_12), "</", k_14, ">")));
          } else {
            out.push(J.str(J.concat("<entry name=", J.call(xml_quoteattr_0, J.filter("string", k_14)), ">", J.call(xml_enc_0, x_15, call_12), "</entry>")));
          }
        }
      }
      out.push(J.str((J.t(call_12) ? "</object>" : "")));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("string", v_11)) : v)(J.test("sequence", v_11)))) {
      out.push(J.str((J.t(call_12) ? "<list>" : "")));
      {
        let _items3 = J.iter(v_11);
        const _loop3 = J.loop(_items3);
        for (let _i3 = 0; _i3 < _items3.length; _i3++) {
          _loop3.index0 = _i3; const _it3 = _items3[_i3]; let x_16 = _it3;
          out.push(J.str(J.concat("<item>", J.call(xml_enc_0, x_16, call_12), "</item>")));
        }
      }
      out.push(J.str((J.t(call_12) ? "</list>" : "")));
    } else {
      out.push(J.str((J.t(call_12) ? J.call(xml_escape_0, J.filter("string", v_11)) : J.filter("string", v_11))));
    }
    return J.join(out);
  };
  render_extra_keys_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_19 = k.caller;
    let json_dict_17 = p.length > 0 ? p[0] : "json_dict" in k ? k["json_dict"] : undefined;
    let handled_keys_18 = p.length > 1 ? p[1] : "handled_keys" in k ? k["handled_keys"] : undefined;
    if (J.t(J.test("mapping", json_dict_17))) {
      {
        let _items4 = J.iter(json_dict_17);
        _items4 = _items4.filter(_it4 => { let json_key_20 = _it4; return J.t((!J.has(json_key_20, handled_keys_18))); });
        const _loop4 = J.loop(_items4);
        for (let _i4 = 0; _i4 < _items4.length; _i4++) {
          _loop4.index0 = _i4; const _it4 = _items4[_i4]; let json_key_20 = _it4;
          if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.test("string", J.item(json_dict_17, json_key_20))) : v)(J.test("sequence", J.item(json_dict_17, json_key_20))))(J.test("mapping", J.item(json_dict_17, json_key_20))))) {
            out.push(J.str(J.concat("\n<", json_key_20, ">", J.call(xml_enc_0, J.item(json_dict_17, json_key_20), false), "</", json_key_20, ">")));
          } else {
            out.push(J.str(J.concat("\n<", json_key_20, ">", J.filter("string", J.item(json_dict_17, json_key_20)), "</", json_key_20, ">")));
          }
        }
      }
    }
    return J.join(out);
  };
  ns_0 = J.call(J.namespace, J.kw({"system": "", "tools": "", "pending": []}));
  {
    let _items5 = J.iter(messages_0);
    _items5 = _items5.filter(_it5 => { let m_21 = _it5; return J.t(((v) => J.t(v) ? J.attr(m_21, "content") : v)((J.eq(J.attr(m_21, "role"), "system")))); });
    const _loop5 = J.loop(_items5);
    for (let _i5 = 0; _i5 < _items5.length; _i5++) {
      _loop5.index0 = _i5; const _it5 = _items5[_i5]; let m_21 = _it5;
      J.setattr(ns_0, "system", J.concat(J.attr(ns_0, "system"), (J.t(J.attr(ns_0, "system")) ? "\n\n" : ""), J.attr(m_21, "content")));
    }
  }
  if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", tools_0), 0)) : v)(((v) => J.t(v) ? J.test("iterable", tools_0) : v)((tools_0 !== undefined))))) {
    J.setattr(ns_0, "tools", "\n\n# Tools\n\nYou have access to the following functions:\n\n<tools>");
    {
      let _items6 = J.iter(tools_0);
      const _loop6 = J.loop(_items6);
      for (let _i6 = 0; _i6 < _items6.length; _i6++) {
        _loop6.index0 = _i6; const _it6 = _items6[_i6]; let tool_22 = _it6;
        let fn_23 = fn_0;
        let params_24 = params_0;
        fn_23 = (J.t((J.attr(tool_22, "function") !== undefined)) ? J.attr(tool_22, "function") : tool_22);
        J.setattr(ns_0, "tools", J.concat(J.attr(ns_0, "tools"), "\n<function>\n<name>", J.filter("string", J.attr(fn_23, "name")), "</name>"));
        if (J.t(((v) => J.t(v) ? J.filter("trim", J.attr(fn_23, "description")) : v)(((v) => J.t(v) ? J.test("string", J.attr(fn_23, "description")) : v)((J.attr(fn_23, "description") !== undefined))))) {
          J.setattr(ns_0, "tools", J.concat(J.attr(ns_0, "tools"), "\n<description>", J.filter("trim", J.attr(fn_23, "description")), "</description>"));
        }
        J.setattr(ns_0, "tools", J.concat(J.attr(ns_0, "tools"), "\n<parameters>"));
        params_24 = (J.t(((v) => J.t(v) ? J.test("mapping", J.attr(fn_23, "parameters")) : v)((J.attr(fn_23, "parameters") !== undefined))) ? J.attr(fn_23, "parameters") : null);
        if (J.t(((v) => J.t(v) ? J.test("mapping", J.attr(params_24, "properties")) : v)(((v) => J.t(v) ? (J.attr(params_24, "properties") !== undefined) : v)(J.test("mapping", params_24))))) {
          {
            let _items7 = J.iter(J.filter("items", J.attr(params_24, "properties")));
            const _loop7 = J.loop(_items7);
            for (let _i7 = 0; _i7 < _items7.length; _i7++) {
              _loop7.index0 = _i7; const _it7 = _items7[_i7]; let [pname_25, pf_26] = J.unpack(_it7, 2);
              J.setattr(ns_0, "tools", J.concat(J.attr(ns_0, "tools"), "\n<parameter>\n<name>", J.filter("string", pname_25), "</name>"));
              if (J.t(((v) => J.t(v) ? (J.attr(pf_26, "type") !== undefined) : v)(J.test("mapping", pf_26)))) {
                J.setattr(ns_0, "tools", J.concat(J.attr(ns_0, "tools"), "\n<type>", J.call(xml_enc_0, J.attr(pf_26, "type"), false), "</type>"));
              }
              if (J.t(((v) => J.t(v) ? (J.attr(pf_26, "description") !== undefined) : v)(J.test("mapping", pf_26)))) {
                J.setattr(ns_0, "tools", J.concat(J.attr(ns_0, "tools"), "\n<description>", J.filter("trim", J.filter("string", J.attr(pf_26, "description"))), "</description>"));
              }
              J.setattr(ns_0, "tools", J.concat(J.attr(ns_0, "tools"), J.call(render_extra_keys_0, pf_26, ["name", "type", "description"]), "\n</parameter>"));
            }
          }
        }
        J.setattr(ns_0, "tools", J.concat(J.attr(ns_0, "tools"), J.call(render_extra_keys_0, params_24, ["type", "properties"]), "\n</parameters>\n</function>"));
      }
    }
    J.setattr(ns_0, "tools", J.concat(J.attr(ns_0, "tools"), "\n</tools>\n\nIf you choose to call a function ONLY reply in the following format with NO suffix:\n\n<tool_call>\n<function=example_function_name>\n<parameter=example_parameter_1>\nvalue_1\n</parameter>\n<parameter=example_parameter_2>\nThis is the value for the second parameter\nthat can span\nmultiple lines\n</parameter>\n</function>\n</tool_call>\n\n<IMPORTANT>\nReminder:\n- Function calls MUST follow the specified format: an inner <function=...></function> block must be nested within <tool_call></tool_call> XML tags\n- Required parameters MUST be specified\n- You may provide optional reasoning for your function call in natural language BEFORE the function call, but NOT after\n- If there is no function call available, answer the question like normal with your current knowledge and do not tell the user about function calls\n</IMPORTANT>"));
  }
  system_0 = (J.t(J.filter("trim", J.attr(ns_0, "system"))) ? J.concat(J.attr(ns_0, "system"), J.attr(ns_0, "tools")) : (J.t(J.attr(ns_0, "tools")) ? J.filter("trim", J.attr(ns_0, "tools"), "\n") : J.attr(ns_0, "system")));
  if (J.t(J.filter("trim", system_0))) {
    out.push(J.str(J.concat("<|im_start|>system\n", system_0, "<|im_end|>\n")));
  }
  {
    let _items8 = J.iter(messages_0);
    const _loop8 = J.loop(_items8);
    for (let _i8 = 0; _i8 < _items8.length; _i8++) {
      _loop8.index0 = _i8; const _it8 = _items8[_i8]; let m_27 = _it8;
      let reasoning_28 = reasoning_0;
      let content_29 = content_0;
      if (J.t((J.eq(J.attr(m_27, "role"), "tool")))) {
        J.setattr(ns_0, "pending", J.add(J.attr(ns_0, "pending"), [((v) => J.t(v) ? v : "")(J.attr(m_27, "content"))]));
      } else if (J.t((!J.eq(J.attr(m_27, "role"), "system")))) {
        if (J.t(J.attr(ns_0, "pending"))) {
          out.push(J.str("<|im_start|>user\n"));
          {
            let _items9 = J.iter(J.attr(ns_0, "pending"));
            const _loop9 = J.loop(_items9);
            for (let _i9 = 0; _i9 < _items9.length; _i9++) {
              _loop9.index0 = _i9; const _it9 = _items9[_i9]; let r_30 = _it9;
              out.push(J.str(J.concat((J.t(!J.t(J.attr(_loop9, "first"))) ? "\n" : ""), "<tool_response>\n", r_30, "\n</tool_response>")));
            }
          }
          out.push(J.str("<|im_end|>\n"));
          J.setattr(ns_0, "pending", []);
        }
        if (J.t((J.eq(J.attr(m_27, "role"), "assistant")))) {
          out.push(J.str("<|im_start|>assistant\n"));
          reasoning_28 = J.filter("trim", ((v) => J.t(v) ? v : "")(J.attr(m_27, "reasoning_content")));
          if (J.t(reasoning_28)) {
            out.push(J.str(J.concat("<think>\n", reasoning_28, "\n</think>\n\n")));
          }
          content_29 = J.filter("trim", ((v) => J.t(v) ? v : "")(J.attr(m_27, "content")));
          out.push(J.str(content_29));
          {
            let _items10 = J.iter(((v) => J.t(v) ? v : [])(J.attr(m_27, "tool_calls")));
            const _loop10 = J.loop(_items10);
            for (let _i10 = 0; _i10 < _items10.length; _i10++) {
              _loop10.index0 = _i10; const _it10 = _items10[_i10]; let tc_31 = _it10;
              let f_32 = f_0;
              f_32 = (J.t((J.attr(tc_31, "function") !== undefined)) ? J.attr(tc_31, "function") : tc_31);
              out.push(J.str(J.concat((J.t(((v) => J.t(v) ? v : !J.t(J.attr(_loop10, "first")))(content_29)) ? "\n" : ""), "<tool_call>\n<function=", J.attr(f_32, "name"), ">\n")));
              {
                let _items11 = J.iter(J.filter("items", J.attr(f_32, "arguments")));
                const _loop11 = J.loop(_items11);
                for (let _i11 = 0; _i11 < _items11.length; _i11++) {
                  _loop11.index0 = _i11; const _it11 = _items11[_i11]; let [k_33, v_34] = J.unpack(_it11, 2);
                  out.push(J.str(J.concat("<parameter=", k_33, ">\n")));
                  if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.test("string", v_34)) : v)(J.test("sequence", v_34)))(J.test("mapping", v_34)))) {
                    out.push(J.str(J.call(xml_enc_0, v_34, true)));
                  } else {
                    out.push(J.str(J.filter("string", v_34)));
                  }
                  out.push(J.str("\n</parameter>\n"));
                }
              }
              out.push(J.str("</function>\n</tool_call>"));
            }
          }
          out.push(J.str("<|im_end|>\n"));
        } else {
          out.push(J.str(J.concat("<|im_start|>", J.attr(m_27, "role"), "\n", ((v) => J.t(v) ? v : "")(J.attr(m_27, "content")), "<|im_end|>\n")));
        }
      }
    }
  }
  if (J.t(J.attr(ns_0, "pending"))) {
    out.push(J.str("<|im_start|>user\n"));
    {
      let _items12 = J.iter(J.attr(ns_0, "pending"));
      const _loop12 = J.loop(_items12);
      for (let _i12 = 0; _i12 < _items12.length; _i12++) {
        _loop12.index0 = _i12; const _it12 = _items12[_i12]; let r_35 = _it12;
        out.push(J.str(J.concat((J.t(!J.t(J.attr(_loop12, "first"))) ? "\n" : ""), "<tool_response>\n", r_35, "\n</tool_response>")));
      }
    }
    out.push(J.str("<|im_end|>\n"));
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n"));
  }
  return J.join(out);
}
