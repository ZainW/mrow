# Tests that can't carry over

`tools/test_pairs.py --rust <Mrow's apps/desktop/src>` pairs every Rust test with the port's by its
sentence and lists the ones the port asserts less in, or lacks. What reading a pair settled is in
`tools/test_pairs.txt`. These have no pair because they test Rune, or something only the Rust app has:

- `data::analysis::time_checkpoint_comparison`: a measurement, ignored in Rust too.
- `data::tests::parallel_map_keeps_order_and_its_bound`: a helper of the Rust app; the port's reads are jobs on Blood's own workers.
- `ui::detail::diff_view::opening_a_request_whose_files_are_all_viewed_lays_out_once`: a measurement that prints; `--bench-viewer`'s `fold_all` counts the files it lays out.
- `ui::detail::walk::a_row_is_found_by_its_key_as_rune_writes_it_in_a_path`: Rune's paths; the port's rows have ids.
- `ui::detail::a_diffs_categories_are_worked_out_once_and_the_reveals_resolved_once`: that one `Rc` is handed out again; what the categories are is tested in `data/file_category_tests.blood`.
- `ui::markdown::the_text_link_and_rule_colours_are_the_kits_own_in_every_theme`: rune-kit's defaults against Mrow's; the port only has Mrow's.
- `ui::markdown::definitions::the_count_is_never_less_than_what_rune_kit_keeps`: Rust estimates how many bytes rune-kit will keep. Blood charges each address and title as it reads it (`data/markup/inline.blood`); `data/hostile_tests.blood` checks the bytes kept.
- `ui::snooze_date::a_day_is_the_same_day_in_the_kits_type_and_chronos`: turns rune-kit's date into chrono's; the port has one date.
- `ui::spelling::every_element_of_a_field_is_offered_what_only_its_editor_takes`: walks a Rune element tree.
- `ui::theme::a_palette_builds_its_kit_once_and_in_its_own_colours`: a cache of rune-kit's theme, which the port has no copy of.
- `ui::tips::a_tips_words_describe_its_control_less_what_its_name_says`: a helper that takes a tip's words apart; the port's controls say their own, which `app/tips_tests.blood` listens to.
- `ui::tips::beyond_is_what_a_tip_adds_to_a_name`: the same helper.
- `ui::windows::a_menu_a_review_window_cant_draw_says_where_to_go`: the port's menus are drawn in the window they open in (`app/windows_tests.blood`).
