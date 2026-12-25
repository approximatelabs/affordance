//! File-local lexical bindings. Runtime values retain source names; only loader keys are private.
use crate::{
    ast::Sym,
    emit::Encoder,
    interp::{Constant, Program},
    parser::Module,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Default)]
pub struct Scope {
    pub bindings: HashMap<Sym, Binding>,
    pub exports: HashMap<Sym, Binding>,
    pub types: Rc<HashMap<String, crate::tsx::TsType>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Binding {
    pub module: Sym,
    pub name: Sym,
}

pub(crate) fn key(module: &Sym, name: &Sym) -> Binding {
    Binding {
        module: module.clone(),
        name: name.clone(),
    }
}

/// Install one parsed module after its dependencies have been linked.
pub(crate) fn link(program: &mut Program, id: Sym, module: Module, mut scope: Scope) -> Result<(), String> {
    scope = declarations(&id, &module, scope)?;
    program
        .funcs
        .extend(module.funcs.into_iter().map(|(name, f)| (key(&id, &name), f)));
    program.consts.extend(
        module
            .consts
            .into_iter()
            .map(|(name, e)| Constant::new(key(&id, &name), e)),
    );
    program.pragmas.extend(module.pragmas);
    program.modules.insert(id, scope);
    Ok(())
}

/// One declaration/export validation path for startup files and source modules.
pub(crate) fn declarations(id: &Sym, module: &Module, mut scope: Scope) -> Result<Scope, String> {
    for name in module.funcs.keys().chain(module.consts.iter().map(|(name, _)| name)) {
        if scope.bindings.insert(name.clone(), key(id, name)).is_some() {
            return Err(format!("{id}: duplicate module binding `{name}`"));
        }
    }
    for (public, local) in &module.exports {
        let target = scope
            .bindings
            .get(local)
            .ok_or_else(|| format!("{id}: export `{public}` refers to undefined binding `{local}`"))?;
        scope.exports.insert(public.clone(), target.clone());
    }
    scope.types = Rc::new(module.types.clone());
    Ok(scope)
}

pub(crate) fn load(
    program: &mut Program,
    path: &Path,
    enc: &Encoder,
    seen: &mut HashSet<PathBuf>,
    active: &mut Vec<PathBuf>,
) -> Result<Sym, String> {
    let canon = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    let id: Sym = Rc::from(canon.to_string_lossy().as_ref());
    if !program.roots.is_empty() && !program.roots.iter().any(|r| canon.starts_with(r)) {
        let from = active
            .last()
            .map_or_else(|| "the app".to_string(), |p| p.display().to_string());
        // A library the file belongs to (a views/ checkout) is one the deployment can name.
        let library = canon.ancestors().skip(1).find(|d| d.join("index.json").is_file());
        let fix = library.map_or_else(String::new, |l| {
            format!(
                "; to import from it, set \"library\": \"{}\" in the deployment",
                l.display()
            )
        });
        return Err(format!(
            "{from}: {} is outside the app: modules come from the app's directory or the library ({}){fix}",
            path.display(),
            program
                .roots
                .iter()
                .map(|r| r.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if active.contains(&canon) {
        let chain = active
            .iter()
            .chain(std::iter::once(&canon))
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(" -> ");
        return Err(format!("cyclic module imports are not supported: {chain}"));
    }
    if !seen.insert(canon.clone()) {
        return Ok(id);
    }
    let source = std::fs::read_to_string(&canon).map_err(|e| format!("{id}: {e}"))?;
    install(program, id, &canon, &source, enc, seen, active)
}

/// The id of `affordance:model`, the module made from the deployment's model templates
/// (`affordance_library::model_module`).
const MODEL: &str = "affordance:model";

/// Parse and link one module's source. `canon` is its file (for a made module, the file its
/// relative imports are read from).
fn install(
    program: &mut Program,
    id: Sym,
    canon: &Path,
    source: &str,
    enc: &Encoder,
    seen: &mut HashSet<PathBuf>,
    active: &mut Vec<PathBuf>,
) -> Result<Sym, String> {
    let canon = canon.to_path_buf();
    if canon.extension().is_some_and(|e| e == "tss") {
        for mut rule in crate::style::parse(source, &id)? {
            rule.order = program.styles.len();
            program.styles.push(rule);
        }
        return Ok(id);
    }
    if canon.extension().is_none_or(|e| e != "tsx") {
        return Err(format!("{id}: views are .tsx files (styles .tss)"));
    }
    let mut parser = crate::parser::Parser::new(source, &id);
    parser.specials = &enc.special_strings;
    parser.special_ids = Some(&enc.added);
    let module = parser.module_tsx()?;
    if active.is_empty() {
        program.root = id.clone();
        if !module.funcs.contains_key(&program.entry)
            && let Some(default) = module.exports.get("default")
        {
            program.entry = default.clone();
        }
    }
    active.push(canon.clone());
    let mut scope = Scope::default();
    for import in &module.imports {
        let dependency = if import.path == MODEL {
            if !program.modules.contains_key(MODEL) {
                // The library: the one the importing file belongs to (`<library>/lib/model.tsx`
                // asks for this module), else the one the root app lives in, or the bundled one.
                let is_library = |d: &Path| d.join("template_apps/index.json").is_file();
                let library = match canon.ancestors().skip(1).find(|d| is_library(d)) {
                    Some(library) => library.to_path_buf(),
                    None => affordance_library::for_app(Path::new(program.root.as_ref()))?,
                };
                let library = library
                    .canonicalize()
                    .map_err(|e| format!("library {}: {e}", library.display()))?;
                let made = affordance_library::model_module(&library, &program.templates)?;
                // Its imports are absolute paths into the library.
                install(
                    program,
                    Rc::from(MODEL),
                    &library.join("lib/model.tsx"),
                    &made,
                    enc,
                    seen,
                    active,
                )?;
            }
            Rc::from(MODEL)
        } else if import.path.starts_with("affordance:") {
            if !program.modules.contains_key(import.path.as_str()) {
                return Err(format!("{id}: unknown built-in module `{}`", import.path));
            }
            Rc::from(import.path.as_str())
        } else if let Some(rest) = import.path.strip_prefix("@affordance/") {
            // The library, as an import map names it: the deployment's `library` or the bundled one.
            let library = program.roots.get(1).cloned().ok_or_else(|| {
                format!(
                    "{id}: {} imports from the library, and none is configured (affordance run provides it)",
                    import.path
                )
            })?;
            load(program, &library.join(rest), enc, seen, active)?
        } else {
            load(program, &canon.parent().unwrap().join(&import.path), enc, seen, active)?
        };
        for (public, local) in &import.bindings {
            let target = program
                .modules
                .get(&dependency)
                .and_then(|s| s.exports.get(public))
                .ok_or_else(|| format!("{id}: module `{}` has no export `{public}`", import.path))?;
            if scope.bindings.insert(local.clone(), target.clone()).is_some() {
                return Err(format!("{id}: duplicate import binding `{local}`"));
            }
        }
    }
    active.pop();
    link(program, id.clone(), module, scope)?;
    Ok(id)
}

static NEXT_MODULE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

type Types = Rc<HashMap<String, crate::tsx::TsType>>;

/// The names a module declares and imports, and where each is among its cells.
type Names = Rc<crate::hash::HashMap<Sym, u32>>;

/// The instances of a program's modules, each at its module's place (`Start`).
pub(crate) type Instances = Rc<Vec<Rc<Instance>>>;

/// A lexical module instance. Runtime functions own this environment, not a lookup into
/// whichever startup Program happens to be executing them.
#[derive(Debug)]
pub struct Instance {
    /// Monotonic id used as a cache key (immune to allocator address reuse after `loadModule` drops).
    pub(crate) id: u64,
    pub(crate) types: Types,
    /// The same for every instance of the module.
    names: Names,
    /// What each name stands for in this instance; none once the instance is taken apart.
    pub(crate) cells: std::cell::RefCell<Vec<Cell>>,
    pub(crate) frozen: std::cell::Cell<bool>,
}
#[derive(Debug)]
pub(crate) enum Cell {
    Uninitialized,
    Ready(crate::value::Value),
    Function(Rc<crate::ast::Func>),
    /// A name of another module, by its place there.
    Alias(Rc<Instance>, u32),
    Unavailable(String),
}
impl Instance {
    pub(crate) fn new(types: Types, names: Names, cells: Vec<Cell>) -> Rc<Self> {
        Rc::new(Self {
            id: NEXT_MODULE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            types,
            names,
            cells: cells.into(),
            frozen: std::cell::Cell::new(false),
        })
    }
    /// The one instance with no bindings: the scope of a run before its constants are ready. It is
    /// frozen, so that nothing writes to what the runs of a thread share.
    pub(crate) fn none() -> Rc<Self> {
        thread_local! {
            static NONE: Rc<Instance> = {
                let none = Instance::new(Default::default(), Default::default(), vec![]);
                none.frozen.set(true);
                none
            };
        }
        NONE.with(Rc::clone)
    }
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.names.contains_key(name)
    }
    /// Where `name` is among the cells.
    pub(crate) fn place(&self, name: &str) -> Option<u32> {
        self.names.get(name).copied()
    }
    pub(crate) fn get(self: &Rc<Self>, name: &str) -> crate::value::Value {
        self.place(name).map_or(crate::value::Value::Undef, |at| self.at(at))
    }
    /// What the name at a place stands for.
    pub(crate) fn at(self: &Rc<Self>, at: u32) -> crate::value::Value {
        use crate::value::{Function, Value};
        let (module, at) = match self.cells.borrow().get(at as usize) {
            Some(Cell::Ready(v)) => return v.clone(),
            Some(Cell::Function(definition)) => {
                return Value::Func(Rc::new(Function {
                    definition: definition.clone(),
                    module: self.clone(),
                }));
            }
            Some(Cell::Alias(module, at)) => (module.clone(), *at),
            Some(Cell::Uninitialized) => return crate::interp::uninitialized(),
            _ => return Value::Undef,
        };
        module.at(at)
    }
    /// Whether `name` is a constant or an import of one, evaluated, whose value passes `test`.
    pub(crate) fn is_ready(&self, name: &str, test: impl Fn(&crate::value::Value) -> bool) -> bool {
        let Some(at) = self.place(name) else {
            return false;
        };
        match self.cells.borrow().get(at as usize) {
            Some(Cell::Ready(v)) => test(v),
            Some(Cell::Alias(module, at)) => {
                matches!(module.cells.borrow().get(*at as usize), Some(Cell::Ready(v)) if test(v))
            }
            _ => false,
        }
    }
    pub(crate) fn unavailable(&self, name: &str) -> Option<String> {
        self.unavailable_at(self.place(name)?)
    }
    fn unavailable_at(&self, at: u32) -> Option<String> {
        match self.cells.borrow().get(at as usize) {
            Some(Cell::Unavailable(error)) => Some(error.clone()),
            Some(Cell::Alias(module, at)) => module.unavailable_at(*at),
            _ => None,
        }
    }
    pub(crate) fn initialize(self: &Rc<Self>, at: u32, value: crate::value::Value) {
        crate::value::freeze(&value);
        crate::heap::note_module_write(self, &value);
        self.set(at, Cell::Ready(value));
    }
    pub(crate) fn set(&self, at: u32, cell: Cell) {
        self.cells.borrow_mut()[at as usize] = cell;
    }
}

/// Every module of a program as a run finds it before it evaluates a constant. Worked out once: a
/// run makes its instances from it without looking a name up.
pub(crate) struct Start {
    modules: Vec<Blank>,
    /// Where each module is in `modules`.
    places: HashMap<Sym, usize>,
    /// Each constant's module and its place there.
    pub(crate) constants: Vec<(usize, u32)>,
}

struct Blank {
    types: Types,
    names: Names,
    cells: Vec<BlankCell>,
}

enum BlankCell {
    Constant,
    Function(Rc<crate::ast::Func>),
    /// The module it is from, and its place there.
    Import(usize, u32),
}

impl Start {
    pub(crate) fn of(program: &Program) -> Start {
        let modules: Vec<(&Sym, &Scope)> = program.modules.iter().collect();
        let places: HashMap<Sym, usize> = modules
            .iter()
            .enumerate()
            .map(|(at, (id, _))| ((*id).clone(), at))
            .collect();
        let names: Vec<Names> = modules
            .iter()
            .map(|(_, scope)| Rc::new(scope.bindings.keys().cloned().zip(0..).collect()))
            .collect();
        let place = |binding: &Binding| {
            let module = places[&binding.module];
            (module, names[module][&binding.name])
        };
        let blanks = modules
            .iter()
            .enumerate()
            .map(|(at, (_, scope))| Blank {
                types: scope.types.clone(),
                names: names[at].clone(),
                // (In the order `names` numbered them.)
                cells: scope
                    .bindings
                    .values()
                    .map(|target| match (place(target), program.funcs.get(target)) {
                        ((module, place), _) if module != at => BlankCell::Import(module, place),
                        (_, Some(function)) => BlankCell::Function(function.clone()),
                        (_, None) => BlankCell::Constant,
                    })
                    .collect(),
            })
            .collect();
        Start {
            constants: program.consts.iter().map(|constant| place(&constant.binding)).collect(),
            modules: blanks,
            places,
        }
    }

    /// Where a module is among the instances.
    pub(crate) fn place(&self, module: &str) -> Option<usize> {
        self.places.get(module).copied()
    }

    /// New instances of every module, their constants not evaluated.
    pub(crate) fn instances(&self) -> Vec<Rc<Instance>> {
        let instances: Vec<_> = self
            .modules
            .iter()
            .map(|blank| {
                Instance::new(
                    blank.types.clone(),
                    blank.names.clone(),
                    Vec::with_capacity(blank.cells.len()),
                )
            })
            .collect();
        for (blank, instance) in self.modules.iter().zip(&instances) {
            let cells = blank.cells.iter().map(|cell| match cell {
                BlankCell::Constant => Cell::Uninitialized,
                BlankCell::Function(function) => Cell::Function(function.clone()),
                BlankCell::Import(module, at) => Cell::Alias(instances[*module].clone(), *at),
            });
            instance.cells.borrow_mut().extend(cells);
        }
        instances
    }
}
