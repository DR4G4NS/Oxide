/// Converts arc's JSON output (unquoted keys and bare string values, e.g. the
/// `rules` tag of an official MSAV: `{alwaysPlayMusic:true,spawns:[{type:dagger,effect:sapped}]}`)
/// into strict JSON that serde_json can parse. Object keys are always quoted
/// (arc also writes numeric team keys like `teams:{0:{...}}`), numeric
/// values/literals stay bare, and already-quoted strings pass through. Strict
/// JSON input also works.
pub(crate) fn arc_json_to_strict(input: &str) -> String {
    let mut output = String::with_capacity(input.len() + 32);
    let bytes = input.as_bytes();
    let mut i = 0;
    // `stack` tracks containers: true = object (`,` implies the next token is
    // a key), false = array. `expecting_key` mirrors the top of the stack.
    let mut stack: Vec<bool> = Vec::new();
    let mut expecting_key = false;
    while i < bytes.len() {
        let c = bytes[i] as char;
        match c {
            '"' => {
                let start = i;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                        continue;
                    }
                    i += 1;
                    if bytes[i - 1] == b'"' {
                        break;
                    }
                }
                output.push_str(&input[start..i]);
                expecting_key = false;
            }
            ' ' | '\t' | '\n' | '\r' => {
                output.push(c);
                i += 1;
            }
            '{' => {
                stack.push(true);
                expecting_key = true;
                output.push(c);
                i += 1;
            }
            '[' => {
                stack.push(false);
                expecting_key = false;
                output.push(c);
                i += 1;
            }
            '}' | ']' => {
                stack.pop();
                expecting_key = false;
                output.push(c);
                i += 1;
            }
            ':' => {
                expecting_key = false;
                output.push(c);
                i += 1;
            }
            ',' => {
                expecting_key = stack.last() == Some(&true);
                output.push(c);
                i += 1;
            }
            _ => {
                // Arc's minimal format permits spaces, colons and even
                // internal quotes in values. The writer escapes backslashes
                // and line breaks before deciding whether it needs quotes.
                let start = i;
                while i < bytes.len()
                    && !matches!(bytes[i], b'}' | b']' | b',' | b'\n' | b'\r')
                    && !(expecting_key && bytes[i] == b':')
                {
                    i += 1;
                }
                let token = input[start..i].trim_end();
                // Only emit valid JSON numbers verbatim. Hex colors such as
                // 00000000 and the Arc float Infinity must stay strings.
                let literal = matches!(token, "true" | "false" | "null")
                    || (matches!(bytes[start], b'-' | b'0'..=b'9')
                        && serde_json::from_str::<serde_json::Number>(token).is_ok());
                if expecting_key || !literal {
                    output.push('"');
                    let mut chars = token.chars();
                    while let Some(ch) = chars.next() {
                        if ch == '"' {
                            output.push('\\');
                        }
                        output.push(ch);
                        if ch == '\\' {
                            output.extend(chars.next());
                        }
                    }
                    output.push('"');
                } else {
                    output.push_str(token);
                }
                expecting_key = false;
            }
        }
    }
    output
}
