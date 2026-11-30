use syn::{
    parse::{Parse, ParseStream},
    Attribute, Ident, LitInt, Result, Token,
};

pub(crate) struct KeyArgument {
    pub name: Ident,
    pub tag: u8,
}

impl Parse for KeyArgument {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let name = input.parse()?;
        input.parse::<Token![,]>()?;
        let tag: Ident = input.parse()?;
        if tag != "tag" {
            return Err(syn::Error::new(tag.span(), "expected tag = N"));
        }
        input.parse::<Token![=]>()?;
        Ok(Self {
            name,
            tag: input.parse::<LitInt>()?.base10_parse()?,
        })
    }
}

pub(crate) fn from_attrs(attrs: &[Attribute]) -> Result<Option<KeyArgument>> {
    let mut forms = attrs
        .iter()
        .filter(|attr| attr.path().is_ident("account_key_arg"));
    let form = forms.next().map(|attr| attr.parse_args()).transpose()?;
    if let Some(extra) = forms.next() {
        return Err(syn::Error::new_spanned(
            extra,
            "declare one address operand per account-key form",
        ));
    }
    Ok(form)
}
