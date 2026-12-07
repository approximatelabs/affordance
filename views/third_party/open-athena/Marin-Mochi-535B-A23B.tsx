// Converted from the chat template of open-athena/Marin-Mochi-535B-A23B by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let _reasoning_mode_0 = ctx["_reasoning_mode"];
  let _custom_instructions_0 = ctx["_custom_instructions"];
  let _xml_tools_list_0 = ctx["_xml_tools_list"];
  let _python_tools_0 = ctx["_python_tools"];
  let _has_aux_header_0 = ctx["_has_aux_header"];
  let bos_token_0 = ctx["bos_token"];
  let enable_thinking_0 = ctx["enable_thinking"];
  let custom_instructions_0 = ctx["custom_instructions"];
  let xml_tools_0 = ctx["xml_tools"];
  let tools_0 = ctx["tools"] ?? null;
  let python_tools_0 = ctx["python_tools"];
  let messages_0 = ctx["messages"];
  let has_tool_calls_0 = ctx["has_tool_calls"];
  let content_0 = ctx["content"];
  let _tool_name_0 = ctx["_tool_name"];
  let _tool_id_0 = ctx["_tool_id"];
  let _attr_name_0 = ctx["_attr_name"];
  let _attr_id_0 = ctx["_attr_id"];
  let tool_content_0 = ctx["tool_content"];
  let ipy_content_0 = ctx["ipy_content"];
  let tool_call_0 = ctx["tool_call"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  out.push(J.str(bos_token_0));
  if (J.t((enable_thinking_0 !== undefined))) {
    if (J.t(J.test("sameas", enable_thinking_0, true))) {
      _reasoning_mode_0 = "/think";
    } else if (J.t(J.test("sameas", enable_thinking_0, false))) {
      _reasoning_mode_0 = "/nothink";
    } else {
      _reasoning_mode_0 = enable_thinking_0;
    }
  } else {
    _reasoning_mode_0 = null;
  }
  _custom_instructions_0 = J.filter("default", custom_instructions_0, null, true);
  _xml_tools_list_0 = J.filter("default", xml_tools_0, [], true);
  if (J.t(((v) => J.t(v) ? tools_0 : v)((tools_0 !== undefined)))) {
    _xml_tools_list_0 = tools_0;
  }
  _python_tools_0 = J.filter("default", python_tools_0, [], true);
  _has_aux_header_0 = ((v) => J.t(v) ? v : _python_tools_0)(((v) => J.t(v) ? v : _xml_tools_list_0)(((v) => J.t(v) ? v : _custom_instructions_0)(!J.t((_reasoning_mode_0 === null)))));
  if (J.t(_has_aux_header_0)) {
    out.push("<|start_header_id|>system<|end_header_id|>");
    if (J.t(!J.t((_reasoning_mode_0 === null)))) {
      out.push("Reasoning: ", J.str(_reasoning_mode_0));
    }
    if (J.t(_custom_instructions_0)) {
      out.push(J.str(J.filter("trim", _custom_instructions_0)));
    }
    if (J.t(((v) => J.t(v) ? v : _python_tools_0)(_xml_tools_list_0))) {
      out.push(J.str("\n### Tools\n"), "\nYou may call one or more functions to assist with the user query.\n");
      if (J.t(_xml_tools_list_0)) {
        out.push("You are provided with function signatures within <tools> </tools> tags:\n\n<tools>\n");
        {
          let _items1 = J.iter(_xml_tools_list_0);
          const _loop1 = J.loop(_items1);
          for (let _i1 = 0; _i1 < _items1.length; _i1++) {
            _loop1.index0 = _i1; const _it1 = _items1[_i1]; let tool_1 = _it1;
            out.push(J.str(J.filter("string", tool_1)));
            if (J.t(!J.t(J.attr(_loop1, "last")))) {
            }
          }
        }
        out.push("</tools>\n\nFor each function call, pass a json object with function name and arguments within <tool_call> </tool_call> tags:\n<tool_call>\n{\"name\": <function-name>, \"arguments\": <args-json-object>}\n</tool_call>\n\n");
      }
      if (J.t(_python_tools_0)) {
        out.push("When you send a message containing Python code between <|python_tag|> and <|eom_id|> tags, it will be executed in a stateful Jupyter notebook environment, and you will then be given the output.\n\nYou can use the following tools in your python code like regular functions:\n<tools>\n");
        {
          let _items2 = J.iter(_python_tools_0);
          const _loop2 = J.loop(_items2);
          for (let _i2 = 0; _i2 < _items2.length; _i2++) {
            _loop2.index0 = _i2; const _it2 = _items2[_i2]; let tool_2 = _it2;
            out.push(J.str(J.filter("string", tool_2)));
            if (J.t(!J.t(J.attr(_loop2, "last")))) {
            }
          }
        }
        out.push("</tools>\n");
      }
    }
    out.push("<|eot_id|>");
  }
  {
    let _items3 = J.iter(messages_0);
    const _loop3 = J.loop(_items3);
    for (let _i3 = 0; _i3 < _items3.length; _i3++) {
      _loop3.index0 = _i3; const _it3 = _items3[_i3]; let message_3 = _it3;
      let has_tool_calls_4 = has_tool_calls_0;
      let content_5 = content_0;
      let _tool_name_6 = _tool_name_0;
      let _tool_id_7 = _tool_id_0;
      let _attr_name_8 = _attr_name_0;
      let _attr_id_9 = _attr_id_0;
      let tool_content_10 = tool_content_0;
      let ipy_content_11 = ipy_content_0;
      let tool_call_12 = tool_call_0;
      has_tool_calls_4 = ((v) => J.t(v) ? J.call(J.attr(message_3, "get"), "tool_calls") : v)(!J.t((J.call(J.attr(message_3, "get"), "tool_calls") === null)));
      if (J.t(!J.t(((v) => J.t(v) ? v : has_tool_calls_4)((J.has(J.call(J.attr(message_3, "get"), "role"), ["tool", "ipython"])))))) {
        if (J.t((J.eq(J.call(J.attr(message_3, "get"), "role"), "assistant")))) {
          out.push("<|start_header_id|>assistant<|end_header_id|>\n");
          content_5 = J.call(J.attr(message_3, "get"), "content");
          if (J.t(J.test("string", content_5))) {
            {
              out.push(J.str(J.filter("trim", content_5)), "<|eot_id|>");
            }
          } else if (J.t(J.test("mapping", content_5))) {
            {
              out.push(J.str(J.filter("trim", J.call(J.attr(content_5, "get"), "text", ""))), "<|eot_id|>");
            }
          } else if (J.t(J.test("iterable", content_5))) {
            {
              {
                let _items4 = J.iter(content_5);
                const _loop4 = J.loop(_items4);
                for (let _i4 = 0; _i4 < _items4.length; _i4++) {
                  _loop4.index0 = _i4; const _it4 = _items4[_i4]; let chunk_13 = _it4;
                  if (J.t((J.eq(J.call(J.attr(chunk_13, "get"), "type"), "text")))) {
                    out.push(J.str(J.filter("trim", J.call(J.attr(chunk_13, "get"), "text", ""))));
                  }
                }
              }
              out.push("<|eot_id|>\n");
            }
          } else {
            {
            }
            out.push("<|eot_id|>\n");
          }
        } else {
          out.push("<|start_header_id|>", J.str(J.item(message_3, "role")), "<|end_header_id|>\n");
          content_5 = J.call(J.attr(message_3, "get"), "content");
          if (J.t(J.test("string", content_5))) {
            out.push(J.str(J.filter("trim", content_5)), "<|eot_id|>\n");
          } else if (J.t(J.test("mapping", content_5))) {
            out.push(J.str(J.filter("trim", J.call(J.attr(content_5, "get"), "text", ""))), "<|eot_id|>\n");
          } else if (J.t(J.test("iterable", content_5))) {
            {
              let _items5 = J.iter(content_5);
              const _loop5 = J.loop(_items5);
              for (let _i5 = 0; _i5 < _items5.length; _i5++) {
                _loop5.index0 = _i5; const _it5 = _items5[_i5]; let chunk_14 = _it5;
                if (J.t((J.eq(J.call(J.attr(chunk_14, "get"), "type"), "text")))) {
                  out.push(J.str(J.filter("trim", J.call(J.attr(chunk_14, "get"), "text", ""))));
                }
              }
            }
            out.push("<|eot_id|>\n");
          } else {
            out.push("<|eot_id|>\n");
          }
        }
      } else if (J.t((J.eq(J.call(J.attr(message_3, "get"), "role"), "tool")))) {
        _tool_name_6 = J.call(J.attr(message_3, "get"), "name");
        _tool_id_7 = J.call(J.attr(message_3, "get"), "tool_call_id");
        _attr_name_8 = (J.t(_tool_name_6) ? J.concat(" name=\"", _tool_name_6, "\"") : "");
        _attr_id_9 = (J.t(_tool_id_7) ? J.concat(" id=\"", _tool_id_7, "\"") : "");
        out.push("<|start_header_id|>tool<|end_header_id|>\n<tool_response", J.str(_attr_name_8), J.str(_attr_id_9), ">");
        tool_content_10 = J.call(J.attr(message_3, "get"), "content");
        if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.test("string", tool_content_10)) : v)(J.test("iterable", tool_content_10)))(J.test("mapping", tool_content_10)))) {
          out.push(J.str(J.filter("tojson", tool_content_10)));
        } else {
          out.push(J.str((J.t(!J.t((tool_content_10 === null))) ? tool_content_10 : "")));
        }
        out.push("</tool_response><|eot_id|>", J.str("\n"));
      } else if (J.t((J.eq(J.call(J.attr(message_3, "get"), "role"), "ipython")))) {
        out.push("<|start_header_id|>ipython<|end_header_id|>\n");
        ipy_content_11 = J.call(J.attr(message_3, "get"), "content");
        if (J.t(J.test("string", ipy_content_11))) {
          out.push(J.str(J.filter("tojson", ({"output": ipy_content_11}))));
        } else if (J.t(J.test("iterable", ipy_content_11))) {
          {
            let _items6 = J.iter(ipy_content_11);
            const _loop6 = J.loop(_items6);
            for (let _i6 = 0; _i6 < _items6.length; _i6++) {
              _loop6.index0 = _i6; const _it6 = _items6[_i6]; let chunk_15 = _it6;
              if (J.t((J.eq(J.call(J.attr(chunk_15, "get"), "type"), "text")))) {
                out.push(J.str(J.filter("tojson", ({"output": J.call(J.attr(chunk_15, "get"), "text", "")}))));
              }
            }
          }
        } else {
          out.push(J.str(J.filter("tojson", ({"output": ipy_content_11}))));
        }
        out.push("<|eot_id|>\n");
      } else if (J.t(has_tool_calls_4)) {
        if (J.t((!J.eq(J.filter("length", J.attr(message_3, "tool_calls")), 1)))) {
          out.push(J.str(J.call(J.raise_exception, "This template expects exactly one tool call per assistant turn.")));
        }
        tool_call_12 = J.attr(J.item(J.attr(message_3, "tool_calls"), 0), "function");
        out.push("<|start_header_id|>assistant<|end_header_id|>\n");
        {
          out.push(J.str(J.add(J.add("{\"name\": \"", J.attr(tool_call_12, "name")), "\", \"arguments\": ")), J.str(J.filter("tojson", J.attr(tool_call_12, "arguments"))), J.str("}"), "<|eot_id|>\n");
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push("<|start_header_id|>assistant<|end_header_id|>\n");
  }
  return out.join("");
}
