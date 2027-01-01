use parol_runtime::Result;

use super::grammar_trait::{OrderLine, OrdersGrammarTrait};

/// Receives the AST of one parsed line from the generated parser.
#[derive(Debug, Default)]
pub struct OrdersGrammar<'t> {
    pub line: Option<OrderLine<'t>>,
}

impl<'t> OrdersGrammarTrait<'t> for OrdersGrammar<'t> {
    fn order_line(&mut self, arg: &OrderLine<'t>) -> Result<()> {
        self.line = Some(arg.clone());
        Ok(())
    }
}
