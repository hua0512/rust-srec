-- "Burn Chat & Back Up to Cloud" frees the local disk, but the subtitle files
-- made for burning the chat in stayed: no later stage receives them. The recipe
-- gets a workflow of its own whose burn-in step deletes them once the video is
-- finished, because the shared "Burn Chat into Video" keeps every file. The
-- step holds the settings of the `ass_burnin` preset, edited or not.
INSERT OR IGNORE INTO pipeline_presets (
    id,
    name,
    description,
    dag_definition,
    pipeline_type,
    created_at,
    updated_at
)
SELECT
    'pipeline-recipe-burn-chat-clean',
    'Burn Chat and Clean Up',
    'Convert chat XML to ASS subtitles, burn them into the paired video segment and delete the subtitle files.',
    json_object(
        'name', 'Burn Chat and Clean Up',
        'steps', json_array(
            json_object(
                'id', 'danmu_to_ass',
                'step', json_object('type', 'preset', 'name', 'danmu_to_ass'),
                'depends_on', json_array()
            ),
            json_object(
                'id', 'ass_burnin',
                'step', json_object(
                    'type', 'inline',
                    'processor', 'ass_burnin',
                    'config', json_set(config, '$.delete_source_ass_on_success', json('true'))
                ),
                'depends_on', json_array('danmu_to_ass')
            )
        )
    ),
    'dag',
    unixepoch('now') * 1000,
    unixepoch('now') * 1000
FROM job_presets
WHERE name = 'ass_burnin'
  AND processor = 'ass_burnin'
  AND CASE WHEN json_valid(config) THEN json_type(config) END = 'object'
  AND EXISTS (SELECT 1 FROM job_presets WHERE name = 'danmu_to_ass');

-- A recipe or a burn-in workflow that somebody edited stays as it is.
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
  AND EXISTS (SELECT 1 FROM pipeline_presets
              WHERE id = 'pipeline-recipe-burn-chat'
                AND name = 'Burn Chat into Video'
                AND dag_definition = '{"name":"Burn Chat into Video","steps":[{"id":"danmu_to_ass","step":{"type":"preset","name":"danmu_to_ass"},"depends_on":[]},{"id":"ass_burnin","step":{"type":"preset","name":"ass_burnin"},"depends_on":["danmu_to_ass"]}]}');
