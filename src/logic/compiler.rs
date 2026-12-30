//! Assembly of processor text and map scripts into executable instructions.

mod fields;
mod source;

use super::executor::{
    ApplyStatusSpec, DrawSpec, DrawType, ExplosionSpec, Instr, LObject, LVar, LogicRule, RadarSort,
    RadarSpec, RadarTarget, SetPropKey, SetPropSpec, SetRuleSpec, SpawnSpec, UcOp, UlocGroup,
    UlocKind, UlocSpec,
};
use super::ops::{
    liquid_id_from_name, team_id_from_token, try_item_id_from_name, Cond, FetchKind, LAccess,
    LookupKind, Op, TileLayer,
};
use crate::compat_target::SimulationVersion;
use std::collections::HashMap;
use std::sync::Arc;

/// Expression AST for `set`/`print` and value operands.
#[derive(Clone, Debug)]
pub enum Expr {
    Num(f64),
    Str(String),
    Content(LObject),
    /// Compile-time UnitType content (`@dagger` etc.).
    UnitType(i16),
    /// Compile-time Team content (`@crux` etc.).
    Team(u8),
    Var(usize),
    Bin(Op, Box<Expr>, Box<Expr>),
}

/// A compiled program: variable table + instructions.
pub struct Program {
    pub vars: Vec<LVar>,
    pub instructions: Vec<Instr>,
    /// Index of the @counter variable.
    pub counter_var: usize,
    /// Index of the @this variable (runtime-filled per tile).
    pub this_var: usize,
    /// Index of the @unit reference maintained by the binding instructions.
    pub unit_var: usize,
    /// Index of the @links variable (runtime-filled).
    pub links_var: usize,
    /// Index of the @ipt variable (runtime-filled).
    pub ipt_var: usize,
    /// Referenced official GlobalVars runtime constants (GlobalVars.java:68-82)
    /// with their var indices, updated every tick by the executor.
    pub runtime_globals: Vec<(usize, RuntimeGlobal)>,
}

/// Official logic MessageType (mindustry.logic.MessageType).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageType {
    Notify,
    Announce,
    Toast,
    Mission,
}

impl MessageType {
    pub fn parse(token: &str) -> Option<MessageType> {
        Some(match token {
            "notify" => MessageType::Notify,
            "announce" => MessageType::Announce,
            "toast" => MessageType::Toast,
            "mission" => MessageType::Mission,
            _ => return None,
        })
    }
}

/// Official GlobalVars state variables refreshed by `GlobalVars.update()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeGlobal {
    Time,
    Tick,
    Second,
    Minute,
    WaveNumber,
    WaveTime,
    MapW,
    MapH,
    Server,
    Client,
}

impl RuntimeGlobal {
    pub fn parse(token: &str) -> Option<RuntimeGlobal> {
        Some(match token {
            "@time" => RuntimeGlobal::Time,
            "@tick" => RuntimeGlobal::Tick,
            "@second" => RuntimeGlobal::Second,
            "@minute" => RuntimeGlobal::Minute,
            "@waveNumber" => RuntimeGlobal::WaveNumber,
            "@waveTime" => RuntimeGlobal::WaveTime,
            "@mapw" => RuntimeGlobal::MapW,
            "@maph" => RuntimeGlobal::MapH,
            "@server" => RuntimeGlobal::Server,
            "@client" => RuntimeGlobal::Client,
            _ => return None,
        })
    }
}

impl Program {
    #[allow(dead_code)]
    pub fn var_index(&self, name: &str) -> Option<usize> {
        self.vars.iter().position(|v| v.name == name)
    }
}

/// Compile standalone source, including aliases supported by older Oxide callers.
pub fn compile(source: &str) -> Option<Arc<Program>> {
    compile_report(source).0
}

/// Compile standalone source and return diagnostics with source line numbers.
pub fn compile_report(source: &str) -> (Option<Arc<Program>>, Vec<String>) {
    compile_processor(source, true, true)
}

/// A world-only statement in a regular processor occupies an invalid/no-op
/// slot. A gated ClientData statement in a world processor can instead
/// disappear during assembly. Labels have already been resolved at that point.
pub(crate) fn compile_processor(
    source: &str,
    privileged: bool,
    allow_logic_data: bool,
) -> (Option<Arc<Program>>, Vec<String>) {
    // Keep standalone callers that use numeric unit aliases and quoted
    // block names. Installed processors use typed runtime operands.
    let mut asm = Assembler::new();
    asm.legacy_aliases = true;
    assemble(asm, source, privileged, allow_logic_data)
}

pub(crate) fn compile_for(
    source: &str,
    privileged: bool,
    allow_logic_data: bool,
    version: SimulationVersion,
) -> (Option<Arc<Program>>, Vec<String>) {
    let mut asm = Assembler::new();
    asm.version = version;
    assemble(asm, source, privileged, allow_logic_data)
}

fn assemble(
    mut asm: Assembler,
    source: &str,
    privileged: bool,
    allow_logic_data: bool,
) -> (Option<Arc<Program>>, Vec<String>) {
    if asm.compile(source, privileged, allow_logic_data).is_none() {
        return (None, asm.diagnostics);
    }
    let program = match (
        asm.counter_var,
        asm.this_var,
        asm.unit_var,
        asm.links_var,
        asm.ipt_var,
    ) {
        (Some(counter_var), Some(this_var), Some(unit_var), Some(links_var), Some(ipt_var)) => {
            Some(Arc::new(Program {
                vars: asm.vars,
                instructions: asm.instructions,
                counter_var,
                this_var,
                unit_var,
                links_var,
                ipt_var,
                runtime_globals: asm.runtime_globals,
            }))
        }
        _ => None,
    };
    (program, asm.diagnostics)
}

pub struct Assembler {
    vars: Vec<LVar>,
    name_map: HashMap<String, usize>,
    instructions: Vec<Instr>,
    /// Named labels -> instruction index.
    labels: HashMap<String, i32>,
    counter_var: Option<usize>,
    this_var: Option<usize>,
    unit_var: Option<usize>,
    links_var: Option<usize>,
    ipt_var: Option<usize>,
    runtime_globals: Vec<(usize, RuntimeGlobal)>,
    warned: std::collections::HashSet<String>,
    /// Compilation diagnostics are collected regardless of the host's
    /// policy on rejecting unknown or malformed statements.
    pub(crate) diagnostics: Vec<String>,
    privileged: bool,
    legacy_aliases: bool,
    version: SimulationVersion,
}

impl Assembler {
    pub(crate) fn new() -> Assembler {
        let mut asm = Assembler {
            vars: Vec::new(),
            name_map: HashMap::new(),
            instructions: Vec::new(),
            labels: HashMap::new(),
            counter_var: None,
            this_var: None,
            unit_var: None,
            links_var: None,
            ipt_var: None,
            runtime_globals: Vec::new(),
            warned: std::collections::HashSet::new(),
            diagnostics: Vec::new(),
            privileged: true,
            legacy_aliases: false,
            version: SimulationVersion::Current,
        };
        // Standard constants (LAssembler constructor).
        asm.counter_var = Some(asm.put_var("@counter", false));
        asm.this_var = Some(asm.put_const_obj("@this", LObject::Null));
        asm.unit_var = Some(asm.put_const_obj("@unit", LObject::Null));
        asm.links_var = Some(asm.put_const_num("@links", 0.0));
        asm.ipt_var = Some(asm.put_const_num("@ipt", 8.0));
        asm
    }

    fn put_var(&mut self, name: &str, constant: bool) -> usize {
        if let Some(idx) = self.name_map.get(name) {
            return *idx;
        }
        let idx = self.vars.len();
        let mut v = LVar::new_var(name);
        v.constant = constant;
        self.vars.push(v);
        self.name_map.insert(name.to_string(), idx);
        idx
    }

    fn put_const_num(&mut self, name: &str, value: f64) -> usize {
        if let Some(idx) = self.name_map.get(name) {
            return *idx;
        }
        let idx = self.vars.len();
        self.vars.push(LVar::new_num(name, value));
        self.name_map.insert(name.to_string(), idx);
        idx
    }

    fn put_const_obj(&mut self, name: &str, value: LObject) -> usize {
        if let Some(idx) = self.name_map.get(name) {
            return *idx;
        }
        let idx = self.vars.len();
        self.vars.push(LVar::new_obj(name, value));
        self.name_map.insert(name.to_string(), idx);
        idx
    }

    /// `asm.var(symbol)`: constants, strings, numbers or named variables.
    fn var(&mut self, symbol: &str) -> usize {
        let symbol = symbol.trim();
        if matches!(
            symbol,
            "@clientMusicPlaying"
                | "@clientTeam"
                | "@clientMobile"
                | "@clientLocale"
                | "@clientUnit"
                | "@clientName"
                | "@clientCurrentMusic"
                | "@server"
                | "@client"
                | "@wait"
        ) {
            if !self.privileged
                || matches!(
                    symbol,
                    "@clientLocale"
                        | "@clientUnit"
                        | "@clientName"
                        | "@clientCurrentMusic"
                        | "@wait"
                )
            {
                return self.put_const_obj(symbol, LObject::Null);
            }
            if matches!(
                symbol,
                "@clientMusicPlaying" | "@clientTeam" | "@clientMobile"
            ) {
                return self.put_const_num(symbol, 0.);
            }
        }
        if symbol == "@queries" {
            return self.put_const_obj(symbol, LObject::Null);
        }
        // @counter etc are already registered by name.
        if let Some(idx) = self.name_map.get(symbol) {
            return *idx;
        }
        if let Some(field) = LAccess::global(symbol) {
            return self.put_const_obj(symbol, LObject::Access(field));
        }
        // string case
        if symbol.len() >= 2 && symbol.starts_with('"') && symbol.ends_with('"') {
            let value = symbol[1..symbol.len() - 1].to_string();
            let key = format!("___{value}");
            if let Some(idx) = self.name_map.get(&key) {
                return *idx;
            }
            let idx = self.vars.len();
            self.vars.push(LVar::new_obj(&key, LObject::Str(value)));
            self.name_map.insert(key, idx);
            return idx;
        }
        let cleaned = symbol.replace(' ', "_");
        // Official GlobalVars state constants (@time, @tick, ...): register
        // them once so the executor refreshes their values every tick
        // (GlobalVars.java:68-82 + update()).
        if let Some(kind) = RuntimeGlobal::parse(&cleaned) {
            let idx = self.put_const_num(&cleaned, 0.0);
            if !self
                .runtime_globals
                .iter()
                .any(|(existing, _)| *existing == idx)
            {
                self.runtime_globals.push((idx, kind));
            }
            return idx;
        }
        // Only the prefixed Arc Align names are constants. Bare names can
        // hold numbers or building references across instructions.
        let align = match cleaned.as_str() {
            "@center" => Some(1.0),
            "@top" => Some(2.0),
            "@bottom" => Some(4.0),
            "@left" => Some(8.0),
            "@right" => Some(16.0),
            "@topLeft" => Some(10.0),
            "@topRight" => Some(18.0),
            "@bottomLeft" => Some(12.0),
            "@bottomRight" => Some(20.0),
            _ => None,
        };
        if let Some(value) = align.or_else(|| parse_number(&cleaned)) {
            return self.put_const_num(&format!("___{cleaned}"), value);
        }
        self.put_var(&cleaned, false)
    }

    /// Installed processors keep Team objects distinct from numeric IDs.
    fn team_expr(&mut self, token: &str) -> Expr {
        if self.legacy_aliases {
            if let Some(team) = team_id_from_token(token) {
                return Expr::Num(team);
            }
        }
        self.expr(&[token.to_string()])
    }

    /// Spawn type operand: resolves literal unit names to UnitType objects.
    fn unit_type_expr(&mut self, token: &str) -> Expr {
        if !self.legacy_aliases {
            return self.expr(&[token.to_owned()]);
        }
        let token = token.trim();
        // Only registered @name content constants are UnitType objects.
        // `parse_unit_type` also accepts numeric console IDs, which must not
        // be used by SpawnUnitI's LAssembler path. Bare names, @numeric, and
        // quoted names remain variables/numbers/strings and fail the runtime
        // `type.obj() instanceof UnitType` gate as Java does.
        if let Some(name) = token.strip_prefix('@') {
            if !name.is_empty() && name.parse::<i16>().is_err() {
                if let Some(id) = crate::game::unit_types::UNIT_NAMES
                    .iter()
                    .find(|(_, registered)| *registered == name)
                    .map(|(id, _)| *id)
                {
                    return Expr::UnitType(id);
                }
            }
        }
        if parse_number(token).is_some() || (token.starts_with('"') && token.ends_with('"')) {
            return self.expr(&[token.to_string()]);
        }
        // Keep variable operands as variables even when their name happens
        // to match a unit content name (e.g. `set dagger @dagger`).
        Expr::Var(self.var(token))
    }

    fn compile(&mut self, source: &str, privileged: bool, allow_logic_data: bool) -> Option<()> {
        self.privileged = privileged;
        let statements = match source::read(source, &mut self.labels) {
            Ok(lines) => lines,
            Err(error) => {
                self.diagnostics.push(error);
                return None;
            }
        };
        let mut built = Vec::with_capacity(statements.len());
        for source::Statement {
            line: line_index,
            mut tokens,
        } in statements
        {
            let statement_name = tokens[0].clone();
            if let Some(layout) = fields::registered(&statement_name) {
                if !privileged && layout.world {
                    built.push(Instr::NoOp);
                    continue;
                }
                if !self.legacy_aliases {
                    layout.complete(&mut tokens);
                }
            }
            if statement_name == "clientdata" {
                if allow_logic_data {
                    // This RPC travels from a client to NetServer. An
                    // unmodified headless host has no channel handlers.
                    // Consume the same instruction and reserve its variables.
                    for token in tokens[1..].iter().take(3) {
                        self.expr(std::slice::from_ref(token));
                    }
                    built.push(Instr::NoOp);
                }
                continue;
            }
            let instr = self.build_statement(&tokens);
            // Avoid diagnosing intentional no-ops on headless hosts.
            if matches!(instr, Instr::NoOp)
                && !is_structural_or_client_noop(&statement_name)
                && !self
                    .diagnostics
                    .iter()
                    .any(|d| d.contains(&format!("'{statement_name}'")))
            {
                self.diagnostics.push(format!(
                    "statement '{statement_name}' at line {} compiled to NoOp",
                    line_index + 1
                ));
            }
            built.push(instr);
        }
        self.instructions = built;
        Some(())
    }
}

fn is_structural_or_client_noop(name: &str) -> bool {
    matches!(
        name,
        "label" | "end" | "noop" | "sync" | "cutscene" | "effect" | "playsound" | "playmusic"
    )
}

impl Assembler {
    /// Resolves a jump target token: numeric instruction index or named label.
    fn resolve_label(&self, token: &str) -> i32 {
        crate::engine::arc_number::index(token)
            .or_else(|| self.labels.get(token).copied())
            .unwrap_or(-1)
    }

    /// Bind all fixed fields, including ignored operands. Building the
    /// typed instruction then reuses these variable indices.
    fn reserve_operands(&mut self, args: &[String], n: usize) {
        for arg in args.iter().take(n) {
            self.expr(std::slice::from_ref(arg));
        }
    }

    fn build_statement(&mut self, tokens: &[String]) -> Instr {
        let name = tokens[0].as_str();
        let args = &tokens[1..];
        match name {
            "set" => {
                if args.len() >= 2 {
                    // 159.7 JAR: LogicIO.read assigns SetStatement.to =
                    // tokens[1] and SetStatement.from = tokens[2] only;
                    // extra tokens are ignored. `set a b + c` therefore
                    // stores the literal value token `b`, never an
                    // expression.
                    let expr = self.expr(&args[1..2]);
                    return Instr::Set(self.var(&args[0]), expr);
                }
                Instr::NoOp
            }
            "op" => {
                if args.len() >= 3 {
                    if let Some(op) = parse_op(&args[0]) {
                        let a = self.expr(&args[2..3]);
                        let b = args
                            .get(3)
                            .map(|token| self.expr(std::slice::from_ref(token)));
                        // Both operand fields are bound before the destination,
                        // even if this operation ignores its second argument.
                        if op.unary() || b.is_some() {
                            return Instr::Op(
                                self.var(&args[1]),
                                op,
                                a,
                                if op.unary() { None } else { b },
                            );
                        }
                    }
                }
                Instr::NoOp
            }
            "select" => {
                // JAR 159.7 LogicIO.read (generated):
                //   select result op comp0 comp1 a b
                // Official SelectI.run:
                //   result.set(op.test(comp0, comp1) ? a : b)
                // — a full var copy (num + object), like `set`.
                if args.len() >= 6 {
                    if let Some(cond) = parse_cond(&args[1]) {
                        let dest = self.var(&args[0]);
                        let a = self.expr(&args[2..3]);
                        let b = self.expr(&args[3..4]);
                        let then_value = self.expr(&args[4..5]);
                        let else_value = self.expr(&args[5..6]);
                        return Instr::Select(dest, cond, a, b, then_value, else_value);
                    }
                }
                Instr::NoOp
            }
            "read" => {
                if args.len() >= 3 {
                    let cell = self.expr(&args[1..2]);
                    let addr = self.expr(&args[2..]);
                    let dest = self.var(&args[0]);
                    return Instr::Read(dest, cell, addr);
                }
                Instr::NoOp
            }
            "write" => {
                if args.len() >= 3 {
                    let cell = self.expr(&args[1..2]);
                    let addr = self.expr(&args[2..]);
                    let value = self.expr(&args[0..1]);
                    return Instr::Write(cell, addr, value);
                }
                Instr::NoOp
            }
            "jump" => {
                if args.len() >= 4 {
                    if let Some(cond) = parse_cond(&args[1]) {
                        let target = self.resolve_label(&args[0]);
                        let a = self.expr(&args[2..3]);
                        let b = self.expr(&args[3..]);
                        return Instr::Jump(target, cond, a, b);
                    }
                    if !self.legacy_aliases {
                        return Instr::NoOp;
                    }
                    // Expression condition form: jump <label> <a> <op> <b>
                    if let Some(cond) = parse_cond(&args[2]) {
                        let target = self.resolve_label(&args[0]);
                        let a = self.expr(&args[1..2]);
                        let b = self.expr(&args[3..]);
                        return Instr::Jump(target, cond, a, b);
                    }
                }
                // Bare condition form: jump <label> <expr>  (non-zero jumps)
                if args.len() >= 2 {
                    let target = self.resolve_label(&args[0]);
                    let a = self.expr(&args[1..]);
                    let b = Expr::Num(0.0);
                    return Instr::Jump(target, Cond::NotEqual, a, b);
                }
                Instr::NoOp
            }
            "wait" => {
                if !args.is_empty() {
                    let value = self.expr(args);
                    return Instr::Wait(value);
                }
                Instr::NoOp
            }
            "getlink" => {
                if args.len() >= 2 {
                    let dest = self.var(&args[0]);
                    let index = self.expr(&args[1..]);
                    return Instr::GetLink(dest, index);
                }
                Instr::NoOp
            }
            "sensor" => {
                if args.len() >= 3 {
                    let target = self.expr(&args[1..2]);
                    let dest = self.var(&args[0]);
                    if let Some(item) = args[2].strip_prefix('@').and_then(LAccess::parse) {
                        return Instr::Sensor(dest, target, item);
                    }
                    return Instr::SensorContent(dest, target, self.expr(&args[2..3]));
                }
                Instr::NoOp
            }
            "print" => {
                let exprs: Vec<Expr> = (0..args.len())
                    .map(|i| self.expr(&args[i..i + 1]))
                    .collect();
                if !exprs.is_empty() {
                    return Instr::Print(exprs);
                }
                Instr::NoOp
            }
            "printchar" => {
                // printchar <value> — appends one character to the print buffer.
                if !args.is_empty() {
                    return Instr::PrintChar(self.expr(&args[0..1]));
                }
                Instr::NoOp
            }
            "draw" => {
                // LStatements.DrawStatement always carries six operand slots
                // (x, y, p1..p4), even when the selected GraphicsType uses
                // fewer. Missing source operands therefore become zero while
                // preserving this statement's single instruction slot.
                if let Some(kind) = args.first().and_then(|token| DrawType::parse(token)) {
                    let zero = || Expr::Num(0.0);
                    let operand = |index: usize, asm: &mut Assembler| {
                        args.get(index + 1)
                            .map(|token| asm.expr(std::slice::from_ref(token)))
                            .unwrap_or_else(zero)
                    };
                    return Instr::Draw(DrawSpec {
                        kind,
                        x: operand(0, self),
                        y: operand(1, self),
                        p1: operand(2, self),
                        p2: operand(3, self),
                        p3: operand(4, self),
                        p4: operand(5, self),
                    });
                }
                if !args.is_empty() {
                    self.warn_unsupported(&format!("draw {}", args[0]));
                } else {
                    self.warn_unsupported("draw");
                }
                Instr::NoOp
            }
            "drawflush" => {
                if !args.is_empty() {
                    return Instr::DrawFlush(self.expr(&args[0..1]));
                }
                Instr::NoOp
            }
            "stop" => {
                // stop — halts the processor at this instruction (official
                // StopI: counter--, yield; ignores any trailing tokens).
                Instr::Stop
            }
            "packcolor" => {
                // packcolor <result> <r> <g> <b> <a>
                if args.len() >= 5 {
                    let result = self.var(&args[0]);
                    let r = self.expr(&args[1..2]);
                    let g = self.expr(&args[2..3]);
                    let b = self.expr(&args[3..4]);
                    let a = self.expr(&args[4..5]);
                    return Instr::PackColor(result, r, g, b, a);
                }
                Instr::NoOp
            }
            "unpackcolor" => {
                // unpackcolor <r> <g> <b> <a> <value>
                if args.len() >= 5 {
                    let r = self.var(&args[0]);
                    let g = self.var(&args[1]);
                    let b = self.var(&args[2]);
                    let a = self.var(&args[3]);
                    let value = self.expr(&args[4..5]);
                    return Instr::UnpackColor(r, g, b, a, value);
                }
                Instr::NoOp
            }
            "printflush" => {
                if !args.is_empty() {
                    let target = self.expr(&args[0..1]);
                    return Instr::PrintFlush(target);
                }
                Instr::NoOp
            }
            "control" => {
                if args.len() >= 2 {
                    let ctrl = args[0].as_str();
                    // An invalid enum never reaches the operand pass. A real
                    // sensor name can be assembled even if it has no setter.
                    if LAccess::parse(ctrl).and_then(LAccess::name) != Some(ctrl) {
                        return Instr::NoOp;
                    }
                    self.reserve_operands(&args[1..], 5);
                    let target = self.expr(&args[1..2]);
                    match ctrl {
                        "enabled" => {
                            let value = if args.len() >= 3 {
                                self.expr(&args[2..3])
                            } else {
                                Expr::Num(1.0)
                            };
                            return Instr::ControlEnabled(target, value);
                        }
                        // JAR LogicIO field order: control shoot target x y shoot
                        "shoot" if args.len() >= 5 => {
                            let x = self.expr(&args[2..3]);
                            let y = self.expr(&args[3..4]);
                            let shoot = self.expr(&args[4..5]);
                            return Instr::ControlShoot(target, x, y, shoot);
                        }
                        // control shootp target unit shoot
                        "shootp" if args.len() >= 4 => {
                            let unit = self.expr(&args[2..3]);
                            let shoot = self.expr(&args[3..4]);
                            return Instr::ControlShootp(target, unit, shoot);
                        }
                        "config" if args.len() >= 3 => {
                            return Instr::ControlConfig(target, self.expr(&args[2..3]));
                        }
                        "color" if args.len() >= 3 => {
                            return Instr::ControlColor(target, self.expr(&args[2..3]));
                        }
                        _ => {
                            self.warn_unsupported(&format!("control {ctrl}"));
                            return Instr::NoOp;
                        }
                    }
                }
                Instr::NoOp
            }
            "sync" if !args.is_empty() => match self.expr(&args[..1]) {
                Expr::Var(index) if !self.vars[index].constant => Instr::Sync(index),
                _ => Instr::NoOp,
            },
            "setrate" => {
                if !args.is_empty() {
                    let value = self.expr(args);
                    return Instr::SetRate(value);
                }
                Instr::NoOp
            }
            "ubind" => {
                if !args.is_empty() {
                    if self.legacy_aliases {
                        let name = args[0].trim_start_matches('@');
                        if let Some(unit_type) = crate::network::units::parse_unit_type(name) {
                            return Instr::Ubind(unit_type);
                        }
                    }
                    return match self.expr(&args[0..1]) {
                        Expr::UnitType(kind) => Instr::Ubind(kind),
                        operand => Instr::UbindExpr(operand),
                    };
                }
                self.warn_unsupported("ubind");
                Instr::NoOp
            }
            "ucontrol" => {
                if args.is_empty() {
                    return Instr::NoOp;
                }
                let sub = args[0].as_str();
                let rest = &args[1..];
                self.reserve_operands(rest, 5);
                match sub {
                    "move" if rest.len() >= 2 => {
                        let x = self.expr(&rest[0..1]);
                        let y = self.expr(&rest[1..2]);
                        Instr::Ucontrol(UcOp::Move(x, y))
                    }
                    "stop" => Instr::Ucontrol(UcOp::Stop),
                    "within" if rest.len() >= 4 => {
                        let x = self.expr(&rest[0..1]);
                        let y = self.expr(&rest[1..2]);
                        let radius = self.expr(&rest[2..3]);
                        let dest = self.var(&rest[3]);
                        Instr::Ucontrol(UcOp::Within(x, y, radius, dest))
                    }
                    "getBlock" if rest.len() >= 4 => {
                        let x = self.expr(&rest[0..1]);
                        let y = self.expr(&rest[1..2]);
                        let block = (rest.len() >= 5).then(|| self.var(&rest[2]));
                        let offset = usize::from(block.is_some());
                        let building = self.var(&rest[2 + offset]);
                        let floor = self.var(&rest[3 + offset]);
                        Instr::Ucontrol(UcOp::GetBlock(x, y, block, building, floor))
                    }
                    "flag" if !rest.is_empty() => {
                        Instr::Ucontrol(UcOp::Flag(self.expr(&rest[0..1])))
                    }
                    "boost" if !rest.is_empty() => {
                        Instr::Ucontrol(UcOp::Boost(self.expr(&rest[0..1])))
                    }
                    "mine" if rest.len() >= 2 => {
                        let x = self.expr(&rest[0..1]);
                        let y = self.expr(&rest[1..2]);
                        Instr::Ucontrol(UcOp::Mine(x, y))
                    }
                    "itemDrop" if rest.len() >= 2 => {
                        let to = self.expr(&rest[0..1]);
                        let amount = self.expr(&rest[1..2]);
                        Instr::Ucontrol(UcOp::ItemDrop(to, amount))
                    }
                    "itemTake" if rest.len() >= 3 => {
                        let from = self.expr(&rest[0..1]);
                        let item = self.expr(&rest[1..2]);
                        let amount = self.expr(&rest[2..3]);
                        Instr::Ucontrol(UcOp::ItemTake(from, item, amount))
                    }
                    "shoot" | "target" if rest.len() >= 3 => {
                        let x = self.expr(&rest[0..1]);
                        let y = self.expr(&rest[1..2]);
                        let shoot = self.expr(&rest[2..3]);
                        if sub == "shoot" {
                            Instr::Ucontrol(UcOp::Shoot(x, y, shoot))
                        } else {
                            Instr::Ucontrol(UcOp::Target(x, y, shoot))
                        }
                    }
                    "build" if rest.len() >= 4 => {
                        let x = self.expr(&rest[0..1]);
                        let y = self.expr(&rest[1..2]);
                        let name = rest[2].trim_start_matches('@').trim_matches('"');
                        let block = if !self.legacy_aliases {
                            Some(self.expr(&rest[2..3]))
                        } else if let Some(id) = crate::game::block_names::block_id_from_name(name)
                        {
                            Some(Expr::Content(LObject::Block(id)))
                        } else if !rest[2].starts_with(['@', '"']) {
                            Some(self.expr(&rest[2..3]))
                        } else {
                            None
                        };
                        if let Some(block) = block {
                            let rotation = self.expr(&rest[3..4]);
                            let config = if rest.len() >= 5 {
                                self.expr(&rest[4..5])
                            } else {
                                Expr::Num(0.)
                            };
                            Instr::Ucontrol(UcOp::Build(x, y, block, rotation, config))
                        } else {
                            self.warn_unsupported("ucontrol build (unknown block)");
                            Instr::NoOp
                        }
                    }
                    "deconstruct" if rest.len() >= 2 => {
                        let x = self.expr(&rest[0..1]);
                        let y = self.expr(&rest[1..2]);
                        Instr::Ucontrol(UcOp::Deconstruct(x, y))
                    }
                    "unbind" => Instr::Ucontrol(UcOp::Unbind),
                    "pathfind" if rest.len() >= 2 => {
                        let x = self.expr(&rest[0..1]);
                        let y = self.expr(&rest[1..2]);
                        Instr::Ucontrol(UcOp::Pathfind(x, y))
                    }
                    "idle" => Instr::Ucontrol(UcOp::Idle),
                    "approach" if rest.len() >= 3 => {
                        let x = self.expr(&rest[0..1]);
                        let y = self.expr(&rest[1..2]);
                        let radius = self.expr(&rest[2..3]);
                        Instr::Ucontrol(UcOp::Approach(x, y, radius))
                    }
                    "autoPathfind" => Instr::Ucontrol(UcOp::AutoPathfind),
                    "targetp" if rest.len() >= 2 => {
                        let unit = self.expr(&rest[0..1]);
                        let shoot = self.expr(&rest[1..2]);
                        Instr::Ucontrol(UcOp::Targetp(unit, shoot))
                    }
                    "payDrop" => Instr::Ucontrol(UcOp::PayDrop),
                    "payTake" if !rest.is_empty() => {
                        Instr::Ucontrol(UcOp::PayTake(self.expr(&rest[0..1])))
                    }
                    "payEnter" => Instr::Ucontrol(UcOp::PayEnter),
                    _ => {
                        self.warn_unsupported(&format!("ucontrol {sub}"));
                        Instr::NoOp
                    }
                }
            }
            "radar" => {
                // RadarStatement writes three filters, sort, source, direction and output.
                if args.len() >= 7 {
                    if let (Some(a), Some(b), Some(c), Some(sort)) = (
                        RadarTarget::parse(&args[0]),
                        RadarTarget::parse(&args[1]),
                        RadarTarget::parse(&args[2]),
                        RadarSort::parse(&args[3]),
                    ) {
                        let from = self.expr(&args[4..5]);
                        let order = self.expr(&args[5..6]);
                        let output = self.var(&args[6]);
                        return Instr::Radar(RadarSpec {
                            from,
                            targets: [a, b, c],
                            sort,
                            order,
                            output,
                        });
                    }
                }
                // Older Oxide programs put the source first.
                // radar <from> <t1> <t2> <t3> <order> <sort> <output>
                if args.len() >= 7 {
                    if let (Some(t1), Some(t2), Some(t3), Some(sort)) = (
                        RadarTarget::parse(&args[1]),
                        RadarTarget::parse(&args[2]),
                        RadarTarget::parse(&args[3]),
                        RadarSort::parse(&args[5]),
                    ) {
                        let from = self.expr(&args[0..1]);
                        let order = self.expr(&args[4..5]);
                        let output = self.var(&args[6]);
                        return Instr::Radar(RadarSpec {
                            from,
                            targets: [t1, t2, t3],
                            sort,
                            order,
                            output,
                        });
                    }
                }
                self.warn_unsupported("radar");
                Instr::NoOp
            }
            "ulocate" => {
                if args.len() >= 6 {
                    if let Some(kind) = UlocKind::parse(&args[0]) {
                        // The reader validates BlockFlag even on ore and spawn
                        // instructions, before allocating any variables.
                        let group = match UlocGroup::parse(&args[1]) {
                            Some(group) => group,
                            None if self.legacy_aliases => UlocGroup::All,
                            None => return Instr::NoOp,
                        };
                        let enemy = self.expr(&args[2..3]);
                        let ore = (kind == UlocKind::Ore).then_some(self.expr(&args[3..4]));
                        // The public grammar always carries an ore operand,
                        // even when its value is ignored by the search.
                        let (x, y, found, building) = if args.len() >= 8 {
                            (
                                self.var(&args[4]),
                                self.var(&args[5]),
                                Some(self.var(&args[6])),
                                self.var(&args[7]),
                            )
                        } else {
                            let offset = usize::from(kind == UlocKind::Ore);
                            if args.len() < 6 + offset {
                                return Instr::NoOp;
                            }
                            (
                                self.var(&args[4 + offset]),
                                self.var(&args[5 + offset]),
                                None,
                                self.var(&args[3 + offset]),
                            )
                        };
                        return Instr::Ulocate(UlocSpec {
                            kind,
                            group,
                            enemy,
                            ore,
                            building,
                            x,
                            y,
                            found,
                        });
                    }
                }
                self.warn_unsupported("ulocate");
                Instr::NoOp
            }
            "setflag" => {
                if args.len() >= 2 {
                    let flag = self.flag_key(&args[0]);
                    let value = self.expr(&args[1..]);
                    return Instr::SetFlag(flag, value);
                }
                Instr::NoOp
            }
            "message" => {
                // JAR LogicIO: message <type> <duration> [outSuccess]
                // (MessageType: notify/announce/toast/mission). Official
                // The headless host consumes all messages. Mission also
                // updates Rules, visible on the next world projection.
                if !args.is_empty() {
                    if let Some(message_type) = MessageType::parse(&args[0]) {
                        let duration = if args.len() >= 2 {
                            self.expr(&args[1..2])
                        } else {
                            Expr::Num(3.0)
                        };
                        // Official default outSuccess is the @wait var; the
                        // headless path only ever writes `1` to it, so an
                        // absent operand simply has nothing to write.
                        let out_success = args.get(2).map(|token| self.var(token));
                        return Instr::FlushMessage(message_type, duration, out_success);
                    }
                }
                Instr::NoOp
            }
            "lookup" => {
                // Official order is kind, destination, index. Preserve
                // unambiguous literal-first programs from older Oxide.
                if args.len() >= 3 {
                    if let Some(kind) = LookupKind::parse(&args[0]) {
                        let legacy =
                            parse_number(&args[1]).is_some() && parse_number(&args[2]).is_none();
                        let result = self.var(&args[if legacy { 2 } else { 1 }]);
                        let index = self.expr(if legacy { &args[1..2] } else { &args[2..3] });
                        return Instr::Lookup(kind, index, result);
                    }
                    // A registered ContentType can have an empty logic
                    // table. Its instruction still binds both operands
                    // and clears the destination on every execution.
                    if include_str!("../game/content_counts.tsv")
                        .lines()
                        .skip(1)
                        .any(|row| row.split('\t').nth(1) == Some(args[0].as_str()))
                    {
                        let result = self.var(&args[1]);
                        self.expr(&args[2..3]);
                        return Instr::Set(result, Expr::Content(LObject::Null));
                    }
                }
                self.warn_unsupported("lookup");
                Instr::NoOp
            }
            "localeprint" => {
                let key = args.first().map_or_else(
                    || Expr::Str("name".into()),
                    |v| self.expr(std::slice::from_ref(v)),
                );
                Instr::LocalePrint(key)
            }
            "makemarker" | "setmarker" => {
                use super::markers::{Action, Spec};
                let make = name == "makemarker";
                let kind = args.first().map(String::as_str);
                let action = if make {
                    Action::make(kind.unwrap_or("shape"))
                } else {
                    Action::set(kind.unwrap_or("pos"))
                };
                // makemarker uses a free string. An unregistered name
                // still consumes operands but creates nothing at runtime.
                if !make && action.is_none() {
                    self.warn_unsupported(name);
                    return Instr::NoOp;
                }
                let id = args
                    .get(1)
                    .map_or(Expr::Num(0.), |v| self.expr(std::slice::from_ref(v)));
                let operands = std::array::from_fn(|i| {
                    args.get(i + 2)
                        .map_or(Expr::Num(if make && i == 2 { 1. } else { 0. }), |v| {
                            self.expr(std::slice::from_ref(v))
                        })
                });
                Instr::Marker(Box::new(Spec {
                    action,
                    id,
                    operands,
                }))
            }
            "bullet" => {
                let result = self.var(args.first().map_or("result", String::as_str));
                let defaults = [
                    "@dagger", "0", "x", "y", "angle", "null", "null", "-1", "1", "1", "-1", "-1",
                ];
                let operands = std::array::from_fn(|i| {
                    let token = args
                        .get(i + 1)
                        .cloned()
                        .unwrap_or_else(|| defaults[i].to_owned());
                    self.expr(std::slice::from_ref(&token))
                });
                Instr::Bullet(Box::new(super::bullet::Spec { result, operands }))
            }
            "query" => {
                use super::query::{Kind, QuerySpec};
                let circle = match args.first().map(String::as_str).unwrap_or("circle") {
                    "circle" => true,
                    "rect" => false,
                    _ => {
                        self.warn_unsupported("query");
                        return Instr::NoOp;
                    }
                };
                let kind = match args.get(1).map(String::as_str).unwrap_or("unit") {
                    "unit" => Kind::Unit,
                    "building" => Kind::Building,
                    "bullet" => Kind::Bullet,
                    _ => {
                        self.warn_unsupported("query");
                        return Instr::NoOp;
                    }
                };
                let result = self.var("@queries");
                let team = args
                    .get(2)
                    .map_or(Expr::Content(LObject::Null), |t| self.team_expr(t));
                let bounds = std::array::from_fn(|i| {
                    args.get(i + 3)
                        .map_or(Expr::Num(if i < 2 { 0. } else { 10. }), |v| {
                            self.expr(std::slice::from_ref(v))
                        })
                });
                Instr::Query(Box::new(QuerySpec {
                    result,
                    circle,
                    kind,
                    team,
                    bounds,
                }))
            }
            "fetch" => {
                // JAR 158.1 `LogicIO.read/write` + FetchStatement:
                // fetch <type> <result> <team> <index> [extra]
                // (team defaults to @sharded, index to 0; the older
                // 4-token form `fetch unit result 0` parsed team=0 and is
                // NOT the 158.1 grammar).
                if args.len() >= 2 {
                    if let Some(kind) = FetchKind::parse(&args[0]) {
                        let result = self.var(&args[1]);
                        let team = args
                            .get(2)
                            .map(|token| self.team_expr(token))
                            .unwrap_or(Expr::Num(1.0)); // @sharded default
                                                        // FetchStatement defaults its final operand to the
                                                        // conveyor block. Quoted names are ordinary strings.
                        let extra = args.get(4).map_or_else(
                            || {
                                Expr::Content(LObject::Block(
                                    crate::game::block_names::block_id_from_name("conveyor")
                                        .unwrap(),
                                ))
                            },
                            |t| self.expr(std::slice::from_ref(t)),
                        );
                        let index = args
                            .get(3)
                            .map(|token| self.expr(std::slice::from_ref(token)))
                            .unwrap_or(Expr::Num(0.0));
                        return Instr::Fetch(kind, result, team, index, extra);
                    }
                }
                self.warn_unsupported("fetch");
                Instr::NoOp
            }
            "format" => {
                // JAR 158.1 FormatStatement: `format <value>` — a single
                // operand substituted into the runtime print buffer
                // (FormatI.run scans the textBuffer for the LAST `{n}`).
                if !args.is_empty() {
                    let value = self.expr(&args[0..1]);
                    return Instr::Format(value);
                }
                self.warn_unsupported("format");
                Instr::NoOp
            }
            "getblock" => {
                // JAR 158.1 GetBlockStatement: `getblock <layer> <result>
                // <x> <y>` — tile coordinates, privileged-only.
                if args.len() >= 4 {
                    if let Some(layer) = TileLayer::parse(&args[0]) {
                        let x = self.expr(&args[2..3]);
                        let y = self.expr(&args[3..4]);
                        let result = self.var(&args[1]);
                        return Instr::GetBlock(layer, result, x, y);
                    }
                }
                self.warn_unsupported("getblock");
                Instr::NoOp
            }
            "setblock" => {
                // JAR 158.1 SetBlockStatement: `setblock <layer> <block>
                // <x> <y> <team> <rotation>` — tile coordinates,
                // privileged-only.
                if args.len() >= 6 {
                    if let Some(layer) = TileLayer::parse(&args[0]) {
                        let x = self.expr(&args[2..3]);
                        let y = self.expr(&args[3..4]);
                        let block = self.expr(&args[1..2]);
                        let team = self.expr(&args[4..5]);
                        let rotation = self.expr(&args[5..6]);
                        return Instr::SetBlock(layer, block, x, y, team, rotation);
                    }
                }
                self.warn_unsupported("setblock");
                Instr::NoOp
            }
            "getflag" => {
                if args.len() >= 2 {
                    let dest = self.var(&args[0]);
                    let flag = self.flag_key(&args[1]);
                    return Instr::GetFlag(dest, flag);
                }
                Instr::NoOp
            }
            "spawn" => {
                // Official v159.7: spawn type x y rotation team result effect
                // Legacy 5-arg: type x y rotation result (team=@sharded, effect=true)
                // Legacy 6-arg with trailing effect: type x y rotation result effect
                // Legacy 6-arg with team: type x y rotation team result (effect=true)
                // `effect` is always a runtime Expr (LVar), never a compile-time bool.
                if args.len() >= 5 {
                    let unit_type = self.unit_type_expr(&args[0]);
                    let default_effect = || Expr::Num(1.0);
                    let (x, y, rotation, team, result, effect) = if args.len() >= 7 {
                        (
                            self.expr(&args[1..2]),
                            self.expr(&args[2..3]),
                            self.expr(&args[3..4]),
                            self.team_expr(&args[4]),
                            self.var(&args[5]),
                            self.expr(&args[6..7]),
                        )
                    } else if args.len() >= 6 {
                        let trailing_effect =
                            matches!(args[5].as_str(), "true" | "false" | "0" | "1");
                        if trailing_effect {
                            (
                                self.expr(&args[1..2]),
                                self.expr(&args[2..3]),
                                self.expr(&args[3..4]),
                                self.team_expr("@sharded"),
                                self.var(&args[4]),
                                self.expr(&args[5..6]),
                            )
                        } else {
                            (
                                self.expr(&args[1..2]),
                                self.expr(&args[2..3]),
                                self.expr(&args[3..4]),
                                self.team_expr(&args[4]),
                                self.var(&args[5]),
                                default_effect(),
                            )
                        }
                    } else {
                        (
                            self.expr(&args[1..2]),
                            self.expr(&args[2..3]),
                            self.expr(&args[3..4]),
                            self.team_expr("@sharded"),
                            self.var(&args[4]),
                            default_effect(),
                        )
                    };
                    return Instr::Spawn(SpawnSpec {
                        unit_type,
                        x,
                        y,
                        rotation,
                        team,
                        result,
                        effect,
                    });
                }
                self.warn_unsupported("spawn");
                Instr::NoOp
            }
            "uradar" => {
                // Official LogicIO UnitRadarStatement field order:
                // t1 t2 t3 sort radar(unused) sortOrder output. Always
                // scans from `@unit` (UnitRadarStatement.build).
                if args.len() >= 7 {
                    if let (Some(t1), Some(t2), Some(t3), Some(sort)) = (
                        RadarTarget::parse(&args[0]),
                        RadarTarget::parse(&args[1]),
                        RadarTarget::parse(&args[2]),
                        RadarSort::parse(&args[3]),
                    ) {
                        let from = self.expr(&["@unit".to_string()]);
                        let order = self.expr(&args[5..6]);
                        let output = self.var(&args[6]);
                        return Instr::Radar(RadarSpec {
                            from,
                            targets: [t1, t2, t3],
                            sort,
                            order,
                            output,
                        });
                    }
                }
                // Handwritten 6-arg form without the unused radar field.
                if args.len() >= 6 {
                    if let (Some(t1), Some(t2), Some(t3), Some(sort)) = (
                        RadarTarget::parse(&args[0]),
                        RadarTarget::parse(&args[1]),
                        RadarTarget::parse(&args[2]),
                        RadarSort::parse(&args[3]),
                    ) {
                        let from = self.expr(&["@unit".to_string()]);
                        let order = self.expr(&args[4..5]);
                        let output = self.var(&args[5]);
                        return Instr::Radar(RadarSpec {
                            from,
                            targets: [t1, t2, t3],
                            sort,
                            order,
                            output,
                        });
                    }
                }
                self.warn_unsupported("uradar");
                Instr::NoOp
            }
            "status" => {
                // Official LogicIO ApplyStatusStatement:
                // status <clear> <effect> <unit> <duration>
                if args.len() >= 3 {
                    let clear = if self.legacy_aliases {
                        parse_status_clear(&args[0])
                    } else {
                        Some(args[0].eq_ignore_ascii_case("true"))
                    };
                    if let Some(clear) = clear {
                        // Only 160.9 rewrites a legacy bare effect name.
                        // In 160.5 it is still an ordinary variable.
                        let legacy = (self.version == SimulationVersion::Current)
                            .then(|| status_content(&format!("status-{}", args[1])))
                            .flatten();
                        let effect = legacy.map_or_else(
                            || self.expr(&args[1..2]),
                            |id| Expr::Content(LObject::Status(id)),
                        );
                        let unit = self.expr(&args[2..3]);
                        let duration = if args.len() >= 4 {
                            self.expr(&args[3..4])
                        } else {
                            Expr::Num(10.0)
                        };
                        return Instr::ApplyStatus(ApplyStatusSpec {
                            clear,
                            effect,
                            unit,
                            duration,
                        });
                    }
                }
                self.warn_unsupported("status");
                Instr::NoOp
            }
            "spawnwave" => {
                // Official LogicIO SpawnWaveStatement: x y natural
                if args.len() >= 3 {
                    let natural = self.expr(&args[2..3]);
                    let x = self.expr(&args[0..1]);
                    let y = self.expr(&args[1..2]);
                    return Instr::SpawnWave(natural, x, y);
                }
                self.warn_unsupported("spawnwave");
                Instr::NoOp
            }
            "setrule" => {
                // Official LogicIO SetRuleStatement:
                // setrule <rule> <value> [p1 p2 p3 p4]
                if args.len() >= 2 {
                    if let Some(rule) = LogicRule::parse(&args[0]) {
                        let value = if self.legacy_aliases
                            && matches!(rule, LogicRule::Ban | LogicRule::Unban)
                        {
                            // Standalone callers historically supplied bare or quoted names.
                            let name = args[1].trim_start_matches('@').trim_matches('"');
                            crate::network::units::parse_unit_type(name)
                                .map(Expr::UnitType)
                                .or_else(|| {
                                    crate::game::block_names::block_id_from_name(name)
                                        .map(|id| Expr::Content(LObject::Block(id)))
                                })
                                .unwrap_or_else(|| self.expr(&args[1..2]))
                        } else {
                            self.expr(&args[1..2])
                        };
                        let p1 = args
                            .get(2)
                            .map(|token| self.team_expr(token))
                            .unwrap_or(Expr::Num(0.0));
                        let p2 = args
                            .get(3)
                            .map(|token| self.expr(std::slice::from_ref(token)))
                            .unwrap_or(Expr::Num(0.0));
                        let p3 = args
                            .get(4)
                            .map(|token| self.expr(std::slice::from_ref(token)))
                            .unwrap_or(Expr::Num(100.0));
                        let p4 = args
                            .get(5)
                            .map(|token| self.expr(std::slice::from_ref(token)))
                            .unwrap_or(Expr::Num(100.0));
                        return Instr::SetRule(SetRuleSpec {
                            rule,
                            value,
                            p1,
                            p2,
                            p3,
                            p4,
                        });
                    }
                }
                self.warn_unsupported("setrule");
                Instr::NoOp
            }
            "explosion" => {
                // Official LogicIO ExplosionStatement:
                // explosion team x y radius damage air ground pierce effect
                if args.len() >= 8 {
                    return Instr::Explosion(ExplosionSpec {
                        team: self.team_expr(&args[0]),
                        x: self.expr(&args[1..2]),
                        y: self.expr(&args[2..3]),
                        radius: self.expr(&args[3..4]),
                        damage: self.expr(&args[4..5]),
                        air: self.expr(&args[5..6]),
                        ground: self.expr(&args[6..7]),
                        pierce: self.expr(&args[7..8]),
                        effect: if args.len() > 8 {
                            self.expr(&args[8..9])
                        } else {
                            Expr::Num(0.)
                        },
                    });
                }
                self.warn_unsupported("explosion");
                Instr::NoOp
            }
            "setprop" => {
                // Official LogicIO SetPropStatement: setprop <type> <of> <value>
                if args.len() >= 3 {
                    let key = parse_setprop_key(&args[0])
                        .unwrap_or_else(|| SetPropKey::Runtime(self.expr(&args[0..1])));
                    let of = self.expr(&args[1..2]);
                    let value = self.expr(&args[2..3]);
                    return Instr::SetProp(SetPropSpec { key, of, value });
                }
                self.warn_unsupported("setprop");
                Instr::NoOp
            }
            "weathersense" => {
                // Official LogicIO WeatherSenseStatement field order: result, weather.
                if args.len() >= 2 {
                    let weather = self.expr(&args[1..2]);
                    let dest = self.var(&args[0]);
                    return Instr::WeatherSense(dest, weather);
                }
                self.warn_unsupported("weathersense");
                Instr::NoOp
            }
            "weatherset" => {
                // Official LogicIO WeatherSetStatement field order: weather, state.
                if args.len() >= 2 {
                    let weather = self.expr(&args[0..1]);
                    let state = self.expr(&args[1..2]);
                    return Instr::WeatherSet(weather, state);
                }
                self.warn_unsupported("weatherset");
                Instr::NoOp
            }
            "end" => Instr::End,
            "label" | "noop" => Instr::NoOp,
            // Headless skips presentation. Operand IDs still participate
            // in SyncVariable, processor reads and the native save body.
            "cutscene" | "effect" | "playsound" | "playmusic" => {
                let (offset, count) = match name {
                    "cutscene" => (1, 4),
                    "effect" => (1, 5),
                    "playsound" => (1, 7),
                    _ => (0, 2),
                };
                self.reserve_operands(args.get(offset..).unwrap_or_default(), count);
                if name == "effect" && args.len() < 6 {
                    self.var("");
                }
                Instr::NoOp
            }
            _ => {
                self.warn_unsupported(name);
                Instr::NoOp
            }
        }
    }

    /// Flags take a runtime LVar. A variable may hold a name, while
    /// content references and numeric literals must keep their types.
    pub(crate) fn flag_key(&mut self, token: &str) -> Expr {
        self.expr(&[token.to_string()])
    }

    fn warn_unsupported(&mut self, name: &str) {
        if self.warned.insert(name.to_string()) {
            log::warn!("Invalid logic instruction '{name}' compiled to NoOp");
        }
        // The located diagnostic is appended by the pass-2 NoOp detector.
    }

    /// Parses an expression from tokens (precedence-climbing).
    fn expr(&mut self, tokens: &[String]) -> Expr {
        let mut pos = 0;
        let parsed = self.parse_expr_bp(tokens, &mut pos, 0);
        // Ignore trailing tokens (should not happen for well-formed code).
        parsed
    }

    fn parse_expr_bp(&mut self, tokens: &[String], pos: &mut usize, min_bp: u8) -> Expr {
        let mut left = self.parse_primary(tokens, pos);
        while *pos < tokens.len() {
            let op_token = tokens[*pos].as_str();
            let Some((op, l_bp, r_bp)) = binary_op_info(op_token) else {
                break;
            };
            if l_bp < min_bp {
                break;
            }
            *pos += 1;
            let right = self.parse_expr_bp(tokens, pos, r_bp);
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
        left
    }

    fn parse_primary(&mut self, tokens: &[String], pos: &mut usize) -> Expr {
        if *pos >= tokens.len() {
            return Expr::Num(0.0);
        }
        let token = tokens[*pos].clone();
        *pos += 1;
        if token == "(" {
            let inner = self.parse_expr_bp(tokens, pos, 0);
            if *pos < tokens.len() && tokens[*pos] == ")" {
                *pos += 1;
            }
            return inner;
        }
        // unary minus
        if token == "-" && *pos < tokens.len() {
            let inner = self.parse_expr_bp(tokens, pos, 9);
            return Expr::Bin(Op::Sub, Box::new(Expr::Num(0.0)), Box::new(inner));
        }
        if token == "!" && *pos < tokens.len() {
            let inner = self.parse_expr_bp(tokens, pos, 9);
            return Expr::Bin(Op::Not, Box::new(Expr::Num(0.0)), Box::new(inner));
        }
        if token.len() >= 2 && token.starts_with('"') && token.ends_with('"') {
            return Expr::Str(token[1..token.len() - 1].to_string());
        }
        // Official GlobalVars constants (not allocated as user variables).
        match token.as_str() {
            "null" => return Expr::Content(LObject::Null),
            "@ctrlProcessor" => return Expr::Num(1.0),
            "@ctrlPlayer" => return Expr::Num(2.0),
            "@ctrlCommand" => return Expr::Num(3.0),
            "@blockCount" => return Expr::Num(LookupKind::Block.count() as f64),
            "@unitCount" => return Expr::Num(LookupKind::Unit.count() as f64),
            "@itemCount" => return Expr::Num(LookupKind::Item.count() as f64),
            "@liquidCount" => return Expr::Num(LookupKind::Liquid.count() as f64),
            "true" => return Expr::Num(1.0),
            "false" => return Expr::Num(0.0),
            "@pi" | "π" => return Expr::Num(f64::from(std::f32::consts::PI)),
            "@e" => return Expr::Num(f64::from(std::f32::consts::E)),
            // Mathf.degRad / Mathf.radDeg (GlobalVars.java:61-63).
            "@degToRad" => return Expr::Num(f64::from(std::f32::consts::PI / 180.)),
            "@radToDeg" => return Expr::Num(f64::from(180. / std::f32::consts::PI)),
            _ => {}
        }
        if let Some(value) = parse_number(&token.replace(' ', "_")) {
            return Expr::Num(value);
        }
        if !self.name_map.contains_key(&token) {
            if let Some(name) = token.strip_prefix('@') {
                if let Some(id) = status_content(name) {
                    return Expr::Content(LObject::Status(id));
                }
                if let Some(id) = crate::game::weather::find(name) {
                    return Expr::Content(LObject::Weather(id));
                }
                if let Some(id) = try_item_id_from_name(name) {
                    return Expr::Content(LObject::Item(id));
                }
                if let Some(id) = liquid_id_from_name(name) {
                    return Expr::Content(LObject::Liquid(id));
                }
                if let Some(id) = crate::game::block_names::block_id_from_name(name) {
                    // LegacyBlock records remain in saves but have no global.
                    if self.legacy_aliases || !(421..=425).contains(&id) {
                        return Expr::Content(LObject::Block(id));
                    }
                }
            }
            if let Some(name) = token.strip_prefix('@') {
                use crate::game::unit_types::{
                    unit_id_from_name, unit_name_from_id, unit_type_internal,
                };
                if let Some(id) = unit_id_from_name(name) {
                    if self.legacy_aliases
                        || (!unit_type_internal(id) && unit_name_from_id(id) == Some(name))
                    {
                        return Expr::UnitType(id);
                    }
                }
                if let Some(team) = team_id_from_token(&token) {
                    if self.legacy_aliases
                        || (team < 6. && !name.bytes().any(|b| b.is_ascii_uppercase()))
                    {
                        return Expr::Team(team as u8);
                    }
                }
            }
        }
        let idx = self.var(&token);
        Expr::Var(idx)
    }
}

fn binary_op_info(token: &str) -> Option<(Op, u8, u8)> {
    Some(match token {
        "||" => (Op::Land, 1, 2),
        "&&" => (Op::And, 3, 4),
        "==" => (Op::Equal, 5, 6),
        "!=" => (Op::NotEqual, 5, 6),
        "===" => (Op::StrictEqual, 5, 6),
        "<" => (Op::LessThan, 7, 8),
        "<=" => (Op::LessThanEq, 7, 8),
        ">" => (Op::GreaterThan, 7, 8),
        ">=" => (Op::GreaterThanEq, 7, 8),
        "+" => (Op::Add, 9, 10),
        "-" => (Op::Sub, 9, 10),
        "*" => (Op::Mul, 11, 12),
        "/" => (Op::Div, 11, 12),
        "%" => (Op::Mod, 11, 12),
        "^" => (Op::Pow, 13, 14),
        "<<" => (Op::Shl, 9, 10),
        ">>" => (Op::Shr, 9, 10),
        _ => return None,
    })
}

fn parse_op(token: &str) -> Option<Op> {
    Some(match token {
        "add" => Op::Add,
        "sub" => Op::Sub,
        "mul" => Op::Mul,
        "div" => Op::Div,
        "idiv" => Op::Idiv,
        "mod" => Op::Mod,
        "emod" => Op::Emod,
        "pow" => Op::Pow,
        "equal" => Op::Equal,
        "notEqual" => Op::NotEqual,
        "land" => Op::Land,
        "lessThan" => Op::LessThan,
        "lessThanEq" => Op::LessThanEq,
        "greaterThan" => Op::GreaterThan,
        "greaterThanEq" => Op::GreaterThanEq,
        "strictEqual" => Op::StrictEqual,
        "shl" => Op::Shl,
        "shr" => Op::Shr,
        "ushr" => Op::Ushr,
        "or" => Op::Or,
        "and" => Op::And,
        "xor" => Op::Xor,
        "not" => Op::Not,
        "max" => Op::Max,
        "min" => Op::Min,
        "angle" => Op::Angle,
        "angleDiff" => Op::AngleDiff,
        "len" => Op::Len,
        "noise" => Op::Noise,
        "abs" => Op::Abs,
        "sign" => Op::Sign,
        "log" => Op::Log,
        "logn" => Op::Logn,
        "log10" => Op::Log10,
        "floor" => Op::Floor,
        "ceil" => Op::Ceil,
        "round" => Op::Round,
        "sqrt" => Op::Sqrt,
        "rand" => Op::Rand,
        "sin" => Op::Sin,
        "cos" => Op::Cos,
        "tan" => Op::Tan,
        "asin" => Op::Asin,
        "acos" => Op::Acos,
        "atan" => Op::Atan,
        _ => return None,
    })
}

fn parse_cond(token: &str) -> Option<Cond> {
    Some(match token {
        "==" | "equal" => Cond::Equal,
        "!=" | "notEqual" | "not" => Cond::NotEqual,
        "<" | "lessThan" => Cond::LessThan,
        "<=" | "lessThanEq" => Cond::LessThanEq,
        ">" | "greaterThan" => Cond::GreaterThan,
        ">=" | "greaterThanEq" => Cond::GreaterThanEq,
        "===" | "strictEqual" => Cond::StrictEqual,
        "always" => Cond::Always,
        _ => return None,
    })
}

fn color_literal(hex: &str) -> Option<f64> {
    use crate::engine::arc_number::digit;

    // Channels occupy exactly two UTF-16 units. An invalid pair gives
    // zero for just that channel, even when it spans a surrogate pair.
    let mut units = hex.encode_utf16();
    let mut packed = 0u32;
    for shift in [24, 16, 8, 0] {
        let Some(first) = units.next() else {
            return (shift == 0).then(|| f64::from_bits(u64::from(packed | 255)));
        };
        let second = units.next()?;
        let channel = (|| {
            let low = digit(char::from_u32(u32::from(second))?, 16)?;
            Some(match char::from_u32(u32::from(first))? {
                '+' => low,
                '-' => low.wrapping_neg(),
                high => digit(high, 16)? * 16 + low,
            })
        })()
        .unwrap_or(0);
        packed |= channel << shift;
    }
    units
        .next()
        .is_none()
        .then(|| f64::from_bits(u64::from(packed)))
}

fn parse_number(token: &str) -> Option<f64> {
    if token.starts_with("@color") || token.starts_with("%[") {
        return source::color(token);
    }
    if let Some(hex) = token.strip_prefix('%') {
        return color_literal(hex);
    }
    let unsigned = token.strip_prefix(['+', '-']).unwrap_or(token);
    for (prefix, shift) in [("0b", 1), ("0x", 4)] {
        if let Some(body) = unsigned.strip_prefix(prefix) {
            let significant = body.trim_start_matches('0');
            if body.is_empty() || significant.chars().count() > 64 / shift {
                return None;
            }
            let value = significant.chars().try_fold(0_u64, |value, c| {
                let digit = crate::engine::arc_number::digit(c, 1 << shift)?;
                Some((value << shift) | u64::from(digit))
            })? as i64;
            return Some(if token.starts_with('-') {
                value.wrapping_neg()
            } else {
                value
            } as f64);
        }
    }
    let first = token.as_bytes().first()?;
    if !matches!(first, b'0'..=b'9' | b'+' | b'-' | b'.') {
        return None;
    }
    let value = crate::engine::arc_number::parse(token)?;
    (!value.is_nan()).then_some(if value.is_finite() { value } else { 0. })
}

fn parse_status_clear(token: &str) -> Option<bool> {
    Some(match token {
        "true" | "1" | "clear" => true,
        "false" | "0" | "apply" => false,
        _ => return None,
    })
}

fn status_content(name: &str) -> Option<i16> {
    let status = name.strip_prefix("status-")?;
    (0..=crate::game::status::STATUS_DYNAMIC)
        .find(|id| crate::game::status::status_name(*id) == Some(status))
}

fn parse_setprop_key(token: &str) -> Option<SetPropKey> {
    if let Some(status) = token.strip_prefix('@').and_then(status_content) {
        return Some(SetPropKey::Status(status));
    }
    let name = token.strip_prefix('@')?;
    if let Some(access) = LAccess::parse(name) {
        return Some(SetPropKey::Access(access));
    }
    if let Some(item) = try_item_id_from_name(name) {
        return Some(SetPropKey::Item(item));
    }
    if let Some(liquid) = liquid_id_from_name(name) {
        return Some(SetPropKey::Liquid(liquid));
    }
    None
}
