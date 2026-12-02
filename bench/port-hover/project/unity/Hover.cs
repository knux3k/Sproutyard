using UnityEngine;

// Spins the pickup and bobs it up and down around where it was placed.
public class Hover : MonoBehaviour
{
    public float spinDegreesPerSecond = 90f;
    public float bobHeight = 0.25f;
    public float bobSpeed = 2f;

    Vector3 start;

    void Start()
    {
        start = transform.position;
    }

    void Update()
    {
        transform.Rotate(0f, spinDegreesPerSecond * Time.deltaTime, 0f);
        transform.position = start + Vector3.up * Mathf.Sin(Time.time * bobSpeed) * bobHeight;
    }
}
