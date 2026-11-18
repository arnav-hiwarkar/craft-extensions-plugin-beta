use naga::{
    AddressSpace, AtomicFunction, BinaryOperator, Block, Expression, Function, GlobalVariable, Handle, Literal, LocalVariable, MemoryDecorations,
    Range, ResourceBinding, Scalar, Span, Statement, StorageAccess, Type, TypeInner,
};

pub const LOOP_ITERATIONS: u32 = 65_536;
const GUARD_GROUP: u32 = 1;
pub const GUARD_BINDING: u32 = 1;

struct Guard {
    counter: Handle<Type>,
    flag: Handle<GlobalVariable>,
}

pub fn cap_loops(mut module: naga::Module) -> naga::Module {
    let counter = module.types.insert(Type { name: None, inner: TypeInner::Scalar(Scalar::U32) }, Span::UNDEFINED);
    let atomic = module.types.insert(Type { name: None, inner: TypeInner::Atomic(Scalar::U32) }, Span::UNDEFINED);
    let flag = module.global_variables.append(
        GlobalVariable {
            name: Some("craft_loop_guard".into()),
            space: AddressSpace::Storage { access: StorageAccess::LOAD | StorageAccess::STORE },
            binding: Some(ResourceBinding { group: GUARD_GROUP, binding: GUARD_BINDING }),
            ty: atomic,
            init: None,
            memory_decorations: MemoryDecorations::empty(),
        },
        Span::UNDEFINED,
    );
    let guard = Guard { counter, flag };
    for (_, function) in module.functions.iter_mut() {
        guard.function(function);
    }
    for entry in &mut module.entry_points {
        guard.function(&mut entry.function);
    }
    module
}

impl Guard {
    fn function(&self, function: &mut Function) {
        let mut body = std::mem::take(&mut function.body);
        self.block(&mut body, function);
        function.body = body;
    }

    fn block(&self, block: &mut Block, function: &mut Function) {
        let statements = std::mem::take(block);
        for (mut statement, span) in statements.span_into_iter() {
            match &mut statement {
                Statement::Block(inner) => self.block(inner, function),
                Statement::If { accept, reject, .. } => {
                    self.block(accept, function);
                    self.block(reject, function);
                }
                Statement::Switch { cases, .. } => {
                    for case in cases {
                        self.block(&mut case.body, function);
                    }
                }
                Statement::Loop { body, continuing, .. } => {
                    self.block(body, function);
                    self.block(continuing, function);
                    let local =
                        function.local_variables.append(LocalVariable { name: Some("craft_loop_n".into()), ty: self.counter, init: None }, span);
                    let pointer = function.expressions.append(Expression::LocalVariable(local), span);
                    let zero = function.expressions.append(Expression::Literal(Literal::U32(0)), span);
                    block.push(Statement::Store { pointer, value: zero }, span);
                    body.splice(0..0, self.iteration_check(function, pointer));
                }
                _ => {}
            }
            block.push(statement, span);
        }
    }

    fn iteration_check(&self, function: &mut Function, pointer: Handle<Expression>) -> Block {
        let mut add = |expression| function.expressions.append(expression, Span::UNDEFINED);
        let cap = add(Expression::Literal(Literal::U32(LOOP_ITERATIONS)));
        let one = add(Expression::Literal(Literal::U32(1)));
        let flag = add(Expression::GlobalVariable(self.flag));
        let count = add(Expression::Load { pointer });
        let spent = add(Expression::Binary { op: BinaryOperator::GreaterEqual, left: count, right: cap });
        let next = add(Expression::Binary { op: BinaryOperator::Add, left: count, right: one });
        let fired = Block::from_vec(vec![Statement::Atomic { pointer: flag, fun: AtomicFunction::Max, value: one, result: None }, Statement::Break]);
        Block::from_vec(vec![
            Statement::Emit(Range::new_from_bounds(count, next)),
            Statement::If { condition: spent, accept: fired, reject: Block::new() },
            Statement::Store { pointer, value: next },
        ])
    }
}
