    // LocationBar's (?) buttons (layout/src/widgets/location_bar.rs): in the source, not in api.json until the gate's autofix step adds and commits them
    impl AzLocationBar {
        pub fn add_detail<I0: Into<AzPreviewDetail>>(&mut self, detail: I0) { unimplemented!() }
        pub fn with_detail<I0: Into<AzPreviewDetail>>(self, detail: I0) -> AzLocationBar { unimplemented!() }
    }
