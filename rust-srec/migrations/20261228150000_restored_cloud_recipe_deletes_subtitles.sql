-- "Burn Chat & Back Up to Cloud" uses "Burn Chat and Clean Up", which deletes
-- the subtitle files, unless somebody edited the recipe or its burn-in workflow.
-- The workflow is compared by content, because restoring a backup writes it with
-- its keys in another order.
UPDATE pipeline_recipes
SET paired_workflow = 'Burn Chat and Clean Up',
    updated_at = unixepoch('now') * 1000
WHERE id = 'recipe-burn-and-cloud'
  AND segment_workflow IS NULL
  AND paired_workflow = 'Burn Chat into Video'
  AND session_workflow = 'Upload and Clean Up'
  AND EXISTS (SELECT 1 FROM pipeline_presets
              WHERE id = 'pipeline-recipe-burn-chat-clean'
                AND name = 'Burn Chat and Clean Up')
  AND EXISTS (
    WITH shipped(definition) AS (VALUES
        ('{"name":"Burn Chat into Video","steps":[{"id":"danmu_to_ass","step":{"type":"preset","name":"danmu_to_ass"},"depends_on":[]},{"id":"ass_burnin","step":{"type":"preset","name":"ass_burnin"},"depends_on":["danmu_to_ass"]}]}')
    )
    SELECT 1
    FROM shipped
    JOIN pipeline_presets stored
        ON stored.id = 'pipeline-recipe-burn-chat' AND stored.name = 'Burn Chat into Video'
    WHERE NOT EXISTS (
        SELECT fullkey, type, atom
        FROM json_tree(CASE WHEN json_valid(stored.dag_definition) THEN stored.dag_definition ELSE 'null' END)
        EXCEPT SELECT fullkey, type, atom FROM json_tree(shipped.definition))
      AND NOT EXISTS (
        SELECT fullkey, type, atom FROM json_tree(shipped.definition)
        EXCEPT SELECT fullkey, type, atom
        FROM json_tree(CASE WHEN json_valid(stored.dag_definition) THEN stored.dag_definition ELSE 'null' END))
  );
