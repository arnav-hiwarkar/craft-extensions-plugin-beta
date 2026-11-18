use naga::{
    AddressSpace, BinaryOperator, Block, Expression, Function, GlobalVariable, Handle, Literal, MemoryDecorations, Range, Scalar, Span, Statement,
    Type, TypeInner,
};

pub const LOOP_ITERATIONS: u32 = 65_536;

pub fn cap_loops(mut module: naga::Module) -> naga::Module {
    let ty = module.types.insert(Type { name: None, inner: TypeInner::Scalar(Scalar::U32) }, Span::UNDEFINED);
    let zero = module.global_expressions.append(Expression::Literal(Literal::U32(0)), Span::UNDEFINED);
    let counter = module.global_variables.append(
        GlobalVariable {
            name: Some("craft_loop_iterations".into()),
            space: AddressSpace::Private,
            binding: None,
            ty,
            init: Some(zero),
            memory_decorations: MemoryDecorations::empty(),
        },
        Span::UNDEFINED,
    );
    for (_, function) in module.functions.iter_mut() {
        guard_function(function, counter);
    }
    for entry in &mut module.entry_points {
        guard_function(&mut entry.function, counter);
    }
    module
}

fn guard_function(function: &mut Function, counter: Handle<GlobalVariable>) {
    let mut body = std::mem::take(&mut function.body);
    guard_block(&mut body, function, counter);
    function.body = body;
}

fn guard_block(block: &mut Block, function: &mut Function, counter: Handle<GlobalVariable>) {
    for (statement, _) in block.span_iter_mut() {
        match statement {
            Statement::Block(inner) => guard_block(inner, function, counter),
            Statement::If { accept, reject, .. } => {
                guard_block(accept, function, counter);
                guard_block(reject, function, counter);
            }
            Statement::Switch { cases, .. } => {
                for case in cases {
                    guard_block(&mut case.body, function, counter);
                }
            }
            Statement::Loop { body, continuing, .. } => {
                guard_block(body, function, counter);
                guard_block(continuing, function, counter);
                let check = iteration_check(function, counter);
                body.splice(0..0, check);
            }
            _ => {}
        }
    }
}

fn iteration_check(function: &mut Function, counter: Handle<GlobalVariable>) -> Block {
    let mut add = |expression| function.expressions.append(expression, Span::UNDEFINED);
    let pointer = add(Expression::GlobalVariable(counter));
    let cap = add(Expression::Literal(Literal::U32(LOOP_ITERATIONS)));
    let one = add(Expression::Literal(Literal::U32(1)));
    let count = add(Expression::Load { pointer });
    let spent = add(Expression::Binary { op: BinaryOperator::GreaterEqual, left: count, right: cap });
    let next = add(Expression::Binary { op: BinaryOperator::Add, left: count, right: one });
    Block::from_vec(vec![
        Statement::Emit(Range::new_from_bounds(count, next)),
        Statement::If { condition: spent, accept: Block::from_vec(vec![Statement::Break]), reject: Block::new() },
        Statement::Store { pointer, value: next },
    ])
}
