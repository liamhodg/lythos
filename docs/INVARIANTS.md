# What must survive an edit

Each linked test name is also a Cargo filter. For example, run `cargo test --locked -p lythos-engine rejected_edits_preserve_redo_and_queued_effects`. Tests under `crates/ui`, `crates/archive` and `crates/model` use packages `lythos-ui`, `lythos-archive` and `lythos-model`.

## 1. Rejected edits preserve the document and previous work

`Session::edit` synchronizes a snapshot, validates the proposed contents and publishes history after successful serialization. The tests compare synchronized member bytes, selection, revisions, both history stacks and queued renderer requests. External side effects of a command such as writing an export are managed separately.

- [every_closed_command_rejects_an_unadvertised_field_before_execution](../crates/engine/tests/it/typed.rs) and [a_stale_or_malformed_file_batch_cannot_turn_into_an_empty_replacement](../crates/engine/tests/it/main.rs) check destructive inputs.
- [encoded_size_budget_includes_headers_padding_and_replacements](../crates/archive/tests/archive.rs) exercises the 2 GiB limit with shared buffers.
- [rejected_edits_preserve_redo_and_queued_effects](../crates/engine/tests/it/main.rs) fails a batch after the first file and simulates failure after a model change.
- [model_publication_failure_keeps_the_previous_revision](../crates/engine/tests/it/main.rs) fills the member table before synchronization.
- [refusing_sidebar_markup_preserves_the_authors_redo_and_pending_effects](../crates/ui/src/chat/sync.rs) exercises the guarded command path.
- [invalid_scene_parameters_leave_content_selection_and_redo_untouched](../crates/engine/tests/it/scene.rs) checks malformed selectors, partial lists and missing settings.
- [a_late_listing_with_the_same_card_count_cannot_redirect_a_delete](../crates/engine/tests/it/scene.rs) rejects a stale order after a move.
- [a_mismatch_blocks_both_edit_adapters_until_the_page_agrees_even_after_history_changes](../crates/engine/tests/it/errors.rs) checks PlayOnly after a mismatch and history changes.
- [rejected_multibyte_draft_blocks_save_navigation_and_close_until_corrected](../crates/ui/tests/it/save.rs) keeps a rejected draft available for correction.

## 2. A failed save preserves the destination

`Archive::save` verifies the new archive, writes a sibling, synchronizes it and verifies readback before replacing the existing file. The file command updates the path, saved revision and recovery ownership after success. Directory synchronization is best effort where unsupported.

- [save_as_confirms_the_final_name_without_redirecting_to_the_open_file](../crates/ui/tests/it/save.rs) checks cancellation and confirmed replacement after adding the extension.
- [a_concurrent_external_write_vetoes_the_final_rename_even_with_overwrite](../crates/engine/src/save.rs) changes the destination during a verified save.
- [completion_preserves_a_newer_revision_and_its_recovery_pair](../crates/engine/src/save.rs) edits again before collecting the receipt.
- [every_save_boundary_preserves_the_previous_file](../crates/archive/src/archive.rs) injects failures at serialization, memory verification, write, sync, readback and rename. The test checks the bytes and sibling cleanup before retrying.
- [a_failed_save_names_the_problem_keeps_the_deck_open_and_unsaved_and_the_original_intact](../crates/engine/tests/it/save.rs) checks the document state.
- [failed_save_and_backup_preserve_the_adopted_copy_and_retry_is_delayed](../crates/engine/tests/it/recovery.rs) checks the last usable backup.
- [palette_close_preserves_recovery_until_explicit_discard_of_that_tab](../crates/ui/tests/it/save.rs) and [close_waits_for_a_successful_save_of_the_prompted_revision](../crates/ui/tests/it/save.rs) cover cancel, discard and edits during save.
- [folder_export_preserves_distinct_names_or_rejects_aliases_before_publication](../crates/archive/tests/archive.rs) checks the destination filesystem’s naming rules.
- [conflicting_members_leave_the_previous_chat_workspace_intact](../crates/ui/src/chat/sync.rs) checks staging failure.

## 3. Undo and redo restore equivalent content

The engine swaps content and selection. Revisions advance. Undo after Save As keeps the new destination. The newest history entry may exceed the byte budget alone.

- [history_shares_the_byte_budget_between_undo_and_redo](../crates/engine/tests/it/main.rs) checks both sides of an undo sequence.
- [generated_ids_resolve_in_a_fresh_session](../crates/engine/tests/it/main.rs) checks that the same commands produce the same block, shot and label references across sessions.
- [links_and_word_joiners_survive_formatting_history_and_reopening](../crates/engine/tests/it/main.rs) checks rich text across commands and a save.
- [templates_reopen_with_one_visible_editable_shot](../crates/engine/tests/it/newdeck.rs) checks explicit and script-defined source decks.
- [replacing_image_bytes_at_the_same_path_invalidates_a_cached_preview](../crates/engine/tests/it/save.rs) checks that a cached asset digest follows undo.
- [stylesheet_changes_invalidate_all_cached_shots_and_undo_restores_their_keys](../crates/engine/tests/it/save.rs) checks the thumbnail cache.
- [equation_typing_never_merges_across_blocks_saves_or_history_navigation](../crates/engine/tests/it/equations.rs) checks the boundaries of a typing burst.
- [seeded_text_history_matches_the_reference_model](../crates/engine/tests/it/stress.rs) compares generated edit sequences against an independent history model.
- [seeded_shot_history_matches_the_reference_model](../crates/engine/tests/it/stress.rs) tracks titles and groups through structural edits, delayed page listings and history navigation.
- [deleting_after_undo_before_the_next_stage_listing_preserves_the_right_cards_on_disk](../crates/engine/tests/it/scene.rs) verifies the surviving titles and shot order after reopening.
- [undoing_the_first_move_protects_the_implicit_order_from_a_late_page](../crates/engine/tests/it/scene.rs) covers decks whose original order lives in the page script.
- [a_replaced_stage_needs_a_new_listing_and_history_keeps_both_mappings](../crates/engine/tests/it/scene.rs) checks raw archive changes across undo and redo.
- [undo_and_redo_restore_the_exact_bytes](../crates/engine/tests/it/main.rs) and [undo_and_redo_keep_the_save_as_path_and_count_as_edits](../crates/engine/tests/it/save.rs) check the byte and path rules.

## 4. A proposal cannot silently replace a newer manual edit

Chat compares base, live and proposed bytes for each member. Absence represents a deletion or a new member. Divergent edits to the same member block the whole batch. The engine checks the expected document and revision again. The decision is per file, including all of `text.json`.

- [conflicting_changes_never_partially_apply_and_retry_is_one_step](../crates/ui/src/chat/sync.rs)
- [deletes_creations_wrong_tab_and_failed_scans_do_not_overwrite_the_deck](../crates/ui/src/chat/sync.rs)
- [independent_files_and_identical_changes_converge_without_extra_history](../crates/ui/src/chat/sync.rs)

## 5. Recovery survives another interruption

`Recovery` adopts a verified pair. Each replacement names the copies it supersedes. Two sessions can branch from one backup, so an older generation alone never authorizes cleanup. Notes without replacement information remain recoverable individually.

- [divergent_recovery](../crates/engine/tests/it/recovery.rs) preserves independent edits from two sessions.
- [overlapping_recovery](../crates/engine/tests/it/recovery.rs) clears the previous copy after an interrupted replacement and a successful save.
- [saving_after_restart_retires_overlapping_generations_only_for_that_deck](../crates/engine/src/recovery.rs)
- [recovery_survives_a_second_crash_before_the_next_tick](../crates/engine/tests/it/recovery.rs)
- [restart_at_each_publication_boundary_finds_a_complete_deck](../crates/engine/src/recovery.rs)
- [closing_a_deck_leaves_the_copies_of_another_run_with_the_same_document_number](../crates/engine/tests/it/recovery.rs)
- The [packaged runner](../tools/smoke.py) also exercises three real launches in order with `recovery_a recovery_b recovery_c`.

## 6. Routine save preserves authored members

The archive writer preserves untouched file payloads. A user edit may serialize the changed model or install required hooks. Thumbnail metadata can be regenerated. The [file format guide](FILE_FORMAT.md) describes those exceptions.

- [routine_save_preserves_custom_runtime_stylesheet_and_unknown_cache_members](../crates/engine/tests/it/save.rs)
- [damaged_stage_is_preserved_until_an_explicit_undoable_repair](../crates/engine/tests/it/main.rs)
- [supported_stage_extensions_and_explicit_null_survive](../crates/model/tests/model.rs)
