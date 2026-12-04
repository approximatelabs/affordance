// Converted from the chat template of Amazon-FMR/Ergo by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let labels_0 = ctx["labels"];
  let default_system_prompt_0 = ctx["default_system_prompt"];
  let text_of_0 = ctx["text_of"];
  let tool_definitions_0 = ctx["tool_definitions"];
  let turn_0 = ctx["turn"];
  let state_0 = ctx["state"];
  let out_0 = ctx["out"];
  let function_0 = ctx["function"];
  let parameters_0 = ctx["parameters"];
  let schema_0 = ctx["schema"];
  let definition_0 = ctx["definition"];
  let arguments_0 = ctx["arguments"];
  let tools_0 = ctx["tools"] ?? null;
  let messages_0 = ctx["messages"];
  let results_0 = ctx["results"];
  let call_ids_0 = ctx["call_ids"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  let enable_thinking_0 = ctx["enable_thinking"];
  labels_0 = ({"system": "System", "developer": "System", "user": "User", "assistant": "Assistant", "tool": "CodeExecutor", "function": "CodeExecutor"});
  default_system_prompt_0 = "You are Ergo, a model built by Amazon. You are a helpful agent that is good at everything. Do not present yourself as a real human being; act as a helpful assistant.";
  text_of_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let content_1 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    if (J.t(J.test("string", content_1))) {
      out.push(J.str(content_1));
    } else if (J.t(((v) => J.t(v) ? !J.t((content_1 === null)) : v)((content_1 !== undefined)))) {
      {
        let _items1 = J.iter(content_1);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let part_3 = _it1;
          if (J.t(J.test("string", part_3))) {
            out.push(J.str(part_3));
          } else if (J.t((J.eq(J.attr(part_3, "type"), "text")))) {
            out.push(J.str(J.attr(part_3, "text")));
          } else {
            out.push(J.str(J.call(J.raise_exception, J.concat("Ergo supports text content only, got ", J.attr(part_3, "type")))));
          }
        }
      }
    }
    return out.join("");
  };
  tool_definitions_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_5 = k.caller;
    let tools_4 = p.length > 0 ? p[0] : "tools" in k ? k["tools"] : undefined;
    let out_6 = out_0;
    out_6 = J.call(J.namespace, J.kw({"definitions": []}));
    {
      let _items2 = J.iter(tools_4);
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let tool_7 = _it2;
        let function_8 = function_0;
        let parameters_9 = parameters_0;
        let schema_10 = schema_0;
        let definition_11 = definition_0;
        function_8 = J.attr(tool_7, "function");
        parameters_9 = J.call(J.attr(function_8, "get"), "parameters");
        if (J.t((parameters_9 === null))) {
          parameters_9 = ({});
        }
        if (J.t(!J.t(J.test("mapping", parameters_9)))) {
          out.push(J.str(J.call(J.raise_exception, "Tool parameters must be a JSON object")));
        }
        schema_10 = J.call(J.namespace, J.kw({"value": ({})}));
        if (J.t((!J.has("type", parameters_9)))) {
          J.setattr(schema_10, "value", ({"type": "object"}));
          if (J.t((!J.has("properties", parameters_9)))) {
            J.setattr(schema_10, "value", J.call(J.dict, J.attr(schema_10, "value"), J.kw({"properties": ({})})));
          }
        }
        {
          let _items3 = J.iter(J.call(J.attr(parameters_9, "items")));
          const _loop3 = J.loop(_items3);
          for (let _i3 = 0; _i3 < _items3.length; _i3++) {
            _loop3.index0 = _i3; const _it3 = _items3[_i3]; let [key_12, value_13] = J.unpack(_it3, 2);
            J.setattr(schema_10, "value", J.call(J.dict, J.attr(schema_10, "value"), J.kw({...({[key_12]: value_13})})));
            if (J.t(((v) => J.t(v) ? (!J.has("properties", parameters_9)) : v)((J.eq(key_12, "type"))))) {
              J.setattr(schema_10, "value", J.call(J.dict, J.attr(schema_10, "value"), J.kw({"properties": ({})})));
            }
          }
        }
        definition_11 = ({"type": "function", "function": ({"name": J.attr(function_8, "name"), "description": ((v) => J.t(v) ? v : "")(J.call(J.attr(function_8, "get"), "description")), "parameters": J.attr(schema_10, "value")})});
        J.setattr(out_6, "definitions", J.add(J.attr(out_6, "definitions"), [definition_11]));
      }
    }
    out.push(J.str(J.concat("\nThe tool definition is:\n\n```json\n", J.filter("tojson", J.attr(out_6, "definitions"), J.kw({"ensure_ascii": false, "separators": [",", ":"], "sort_keys": false})), "\n```")));
    return out.join("");
  };
  turn_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_16 = k.caller;
    let message_14 = p.length > 0 ? p[0] : "message" in k ? k["message"] : undefined;
    let state_15 = p.length > 1 ? p[1] : "state" in k ? k["state"] : undefined;
    if (J.t((!J.has(J.attr(message_14, "role"), labels_0)))) {
      out.push(J.str(J.call(J.raise_exception, J.concat("Unsupported Ergo chat role: ", J.attr(message_14, "role")))));
    }
    out.push(J.str(J.concat((J.t(J.attr(state_15, "started")) ? "\n" : ""), J.item(labels_0, J.attr(message_14, "role")), "<ctrl0>")));
    J.setattr(state_15, "started", true);
    if (J.t((J.eq(J.attr(message_14, "role"), "assistant")))) {
      out.push(J.str(J.concat("<ctrl1>", J.call(text_of_0, J.attr(message_14, "reasoning_content")), "<ctrl2>", J.call(text_of_0, J.attr(message_14, "content")))));
      {
        let _items4 = J.iter(((v) => J.t(v) ? v : [])(J.attr(message_14, "tool_calls")));
        const _loop4 = J.loop(_items4);
        for (let _i4 = 0; _i4 < _items4.length; _i4++) {
          _loop4.index0 = _i4; const _it4 = _items4[_i4]; let call_17 = _it4;
          let arguments_18 = arguments_0;
          arguments_18 = ((v) => J.t(v) ? v : ({}))(J.attr(J.attr(call_17, "function"), "arguments"));
          if (J.t(J.test("string", arguments_18))) {
            out.push(J.str(J.concat("<ctrl3>{\"name\":", J.filter("tojson", J.attr(J.attr(call_17, "function"), "name")), ",\"arguments\":", arguments_18, "}<ctrl4>")));
          } else {
            out.push(J.str(J.concat("<ctrl3>", J.filter("tojson", ({"name": J.attr(J.attr(call_17, "function"), "name"), "arguments": arguments_18}), J.kw({"separators": [",", ":"]})), "<ctrl4>")));
          }
        }
      }
    } else {
      out.push(J.str(J.call(text_of_0, J.attr(message_14, "content"))));
      if (J.t(((v) => J.t(v) ? J.attr(state_15, "tools") : v)((J.eq(J.item(labels_0, J.attr(message_14, "role")), "System"))))) {
        out.push(J.str(J.call(tool_definitions_0, J.attr(state_15, "tools"))));
        J.setattr(state_15, "tools", null);
      }
    }
    out.push(J.str("<ctrl100>"));
    return out.join("");
  };
  state_0 = J.call(J.namespace, J.kw({"started": false, "tools": tools_0, "answered": false}));
  if (J.t((J.eq(J.filter("length", J.filter("list", J.filter("selectattr", messages_0, "role", "in", ["system", "developer"]))), 0)))) {
    out.push(J.str(J.call(turn_0, ({"role": "system", "content": default_system_prompt_0}), state_0)));
  }
  {
    let _items5 = J.iter(messages_0);
    const _loop5 = J.loop(_items5);
    for (let _i5 = 0; _i5 < _items5.length; _i5++) {
      _loop5.index0 = _i5; const _it5 = _items5[_i5]; let message_19 = _it5;
      let results_20 = results_0;
      let call_ids_21 = call_ids_0;
      if (J.t(((v) => J.t(v) ? J.attr(state_0, "answered") : v)((J.has(J.attr(message_19, "role"), ["tool", "function"]))))) {
        continue;
      }
      J.setattr(state_0, "answered", false);
      out.push(J.str(J.call(turn_0, message_19, state_0)));
      if (J.t(((v) => J.t(v) ? J.attr(message_19, "tool_calls") : v)((J.eq(J.attr(message_19, "role"), "assistant"))))) {
        J.setattr(state_0, "answered", true);
        results_20 = J.call(J.namespace, J.kw({"messages": []}));
        {
          let _items6 = J.iter(J.slice(messages_0, J.attr(_loop5, "index"), undefined, undefined));
          const _loop6 = J.loop(_items6);
          for (let _i6 = 0; _i6 < _items6.length; _i6++) {
            _loop6.index0 = _i6; const _it6 = _items6[_i6]; let result_22 = _it6;
            if (J.t((!J.has(J.attr(result_22, "role"), ["tool", "function"])))) {
              break;
            }
            J.setattr(results_20, "messages", J.add(J.attr(results_20, "messages"), [result_22]));
          }
        }
        call_ids_21 = J.filter("list", J.filter("unique", J.filter("map", J.filter("selectattr", J.attr(message_19, "tool_calls"), "id", "defined"), J.kw({"attribute": "id"}))));
        {
          let _items7 = J.iter(call_ids_21);
          const _loop7 = J.loop(_items7);
          for (let _i7 = 0; _i7 < _items7.length; _i7++) {
            _loop7.index0 = _i7; const _it7 = _items7[_i7]; let call_id_23 = _it7;
            {
              let _items8 = J.iter(J.attr(results_20, "messages"));
              _items8 = _items8.filter(_it8 => { let result_24 = _it8; return J.t((J.eq(J.attr(result_24, "tool_call_id"), call_id_23))); });
              const _loop8 = J.loop(_items8);
              for (let _i8 = 0; _i8 < _items8.length; _i8++) {
                _loop8.index0 = _i8; const _it8 = _items8[_i8]; let result_24 = _it8;
                out.push(J.str(J.call(turn_0, result_24, state_0)));
              }
            }
          }
        }
        {
          let _items9 = J.iter(J.attr(results_20, "messages"));
          _items9 = _items9.filter(_it9 => { let result_25 = _it9; return J.t((!J.has(J.attr(result_25, "tool_call_id"), call_ids_21))); });
          const _loop9 = J.loop(_items9);
          for (let _i9 = 0; _i9 < _items9.length; _i9++) {
            _loop9.index0 = _i9; const _it9 = _items9[_i9]; let result_25 = _it9;
            out.push(J.str(J.call(turn_0, result_25, state_0)));
          }
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("\nAssistant<ctrl0><ctrl1>"));
    if (J.t(((v) => J.t(v) ? !J.t(enable_thinking_0) : v)((enable_thinking_0 !== undefined)))) {
      out.push(J.str("<ctrl2>"));
    }
  }
  return out.join("");
}
